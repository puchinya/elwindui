//! Mock-peer tests for the Core-owned container and menu controls (Issue #313 stage ④):
//! `Dropdown`, `ScrollView`, `TabView`/`TabViewItem` and `Menu`/`MenuItem`/`MenuBar`/
//! `MenuBarItem`.

use super::*;
use crate::ui::native::{
    DropdownPeer, MenuBarItemPeer, MenuBarPeer, MenuItemPeer, MenuPeer, NativePeer,
    NativePeerFactory, ScrollViewPeer, TabViewPeer, clear_native_peer_factory,
    register_native_peer_factory,
};

type Log = Rc<RefCell<Vec<String>>>;
type Slot<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

/// Calls a stored callback without holding the slot borrow, like a backend dispatching a native
/// event.
fn fire<T>(slot: &Slot<T>, value: T) {
    let callback = slot.borrow().clone();
    if let Some(callback) = callback {
        callback(value);
    }
}

fn store<T: 'static>(slot: &Slot<T>, callback: Option<Box<dyn Fn(T)>>) {
    *slot.borrow_mut() = callback.map(Rc::from);
}

/// The shared `NativePeer` part of every mock.
macro_rules! mock_native_peer {
    ($ty:ty) => {
        impl NativePeer for $ty {
            fn handle(&self) -> &dyn Any {
                &()
            }
            fn measure(&self, _available: Size) -> Size {
                Size {
                    width: 80.0,
                    height: 24.0,
                }
            }
            fn apply_background(&self, _background: Option<&Brush>) -> bool {
                true
            }
            fn set_tooltip(&self, _tooltip: Option<&str>) {}
            fn supports_text_style(&self) -> bool {
                false
            }
            fn apply_text_style(&self, _style: &crate::graphics::CascadedTextStyle) -> bool {
                true
            }
            fn dispose(&self) {
                self.log.borrow_mut().push("dispose".to_string());
            }
        }
    };
}

struct MockDropdown {
    log: Log,
    on_change: Slot<usize>,
}
mock_native_peer!(MockDropdown);

impl DropdownPeer for MockDropdown {
    fn set_items(&self, texts: &[String]) {
        self.log
            .borrow_mut()
            .push(format!("items:{}", texts.join(",")));
    }
    fn set_selected_index(&self, index: usize) {
        self.log.borrow_mut().push(format!("selected:{index}"));
    }
    fn set_enabled(&self, enabled: bool) {
        self.log.borrow_mut().push(format!("enabled:{enabled}"));
    }
    fn set_on_change(&self, callback: Option<Box<dyn Fn(usize)>>) {
        self.log
            .borrow_mut()
            .push(format!("on_change:{}", callback.is_some()));
        store(&self.on_change, callback);
    }
}

struct MockScrollView {
    log: Log,
}
mock_native_peer!(MockScrollView);

impl ScrollViewPeer for MockScrollView {
    fn set_content(&self, content: Rc<dyn UIElementExt>, owner: Option<Rc<dyn UIElementExt>>) {
        let owned =
            owner.is_some_and(|owner| content.parent().is_none() && Rc::strong_count(&owner) > 0);
        self.log.borrow_mut().push(format!(
            "content:{:p}:{owned}",
            Rc::as_ptr(&content) as *const ()
        ));
    }
    fn set_horizontal_scroll_enabled(&self, enabled: bool) {
        self.log.borrow_mut().push(format!("horizontal:{enabled}"));
    }
    fn set_vertical_scroll_enabled(&self, enabled: bool) {
        self.log.borrow_mut().push(format!("vertical:{enabled}"));
    }
    fn unmount_content(&self) {
        self.log.borrow_mut().push("unmount_content".to_string());
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct MockTabView {
    log: Log,
    on_select: Slot<usize>,
    /// Runs inside the next `set_items`, like a content `on_unmount` hook re-entering Core.
    reenter: RefCell<Option<Box<dyn FnOnce()>>>,
    /// When set, behaves like WinUI 3's `TabViewState::rebuild`: a `set_items` that arrives while
    /// an outer one is still rebuilding is only queued (the outer call processes it before
    /// returning), so the removed tab's content is not yet retired when the nested call returns.
    queue_nested: Cell<bool>,
    rebuilding: Cell<bool>,
    headers_moved: RefCell<Option<Box<dyn Fn()>>>,
    /// Runs inside the next `set_selected_index`, like a focus handler of the page it hides.
    reenter_select: RefCell<Option<Box<dyn FnOnce()>>>,
}
mock_native_peer!(MockTabView);

impl TabViewPeer for MockTabView {
    fn set_items(&self, items: &[Rc<dyn TabViewItemExt>], owner: Option<Rc<dyn UIElementExt>>) {
        let headers: Vec<String> = items
            .iter()
            .map(|item| item.as_ui_element().header())
            .collect();
        self.log
            .borrow_mut()
            .push(format!("items:{}:{}", headers.join(","), owner.is_some()));
        if self.queue_nested.get() && self.rebuilding.get() {
            self.log
                .borrow_mut()
                .push(format!("queued:{}", headers.join(",")));
            return;
        }
        self.rebuilding.set(true);
        let reenter = self.reenter.borrow_mut().take();
        if let Some(reenter) = reenter {
            reenter();
        }
        self.rebuilding.set(false);
        if self.queue_nested.get() {
            self.log.borrow_mut().push("retired".to_string());
        }
    }
    fn set_selected_index(&self, index: usize) {
        self.log.borrow_mut().push(format!("selected:{index}"));
        let reenter = self.reenter_select.borrow_mut().take();
        if let Some(reenter) = reenter {
            reenter();
        }
    }
    fn set_tab_header(&self, index: usize, header: &str) {
        self.log
            .borrow_mut()
            .push(format!("header:{index}:{header}"));
    }
    fn tab_header_bounds(&self) -> Vec<Option<crate::base::Rect>> {
        // The third tab does not fit.
        let area = |x| crate::base::Rect {
            x,
            y: 5.0,
            width: 50.0,
            height: 20.0,
        };
        vec![Some(area(10.0)), Some(area(60.0)), None]
    }
    fn set_on_tab_headers_moved(&self, callback: Option<Box<dyn Fn()>>) {
        *self.headers_moved.borrow_mut() = callback;
    }
    fn set_on_select(&self, callback: Option<Box<dyn Fn(usize)>>) {
        store(&self.on_select, callback);
    }
    fn unmount_content(&self) {
        self.log.borrow_mut().push("unmount_content".to_string());
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct MockMenuItem {
    log: Log,
    on_select: Slot<()>,
}

impl MenuItemPeer for MockMenuItem {
    fn set_text(&self, text: &str) {
        self.log.borrow_mut().push(format!("item_text:{text}"));
    }
    fn set_icon(&self, icon: Option<crate::graphics::IconSource>) {
        self.log
            .borrow_mut()
            .push(format!("item_icon:{}", icon.is_some()));
    }
    fn set_shortcut(&self, shortcut: &str) {
        self.log
            .borrow_mut()
            .push(format!("item_shortcut:{shortcut}"));
    }
    fn set_enabled(&self, enabled: bool) {
        self.log
            .borrow_mut()
            .push(format!("item_enabled:{enabled}"));
    }
    fn set_on_select(&self, callback: Option<Box<dyn Fn()>>) {
        store(
            &self.on_select,
            callback.map(|callback| Box::new(move |()| callback()) as Box<dyn Fn(())>),
        );
    }
    fn dispose(&self) {
        self.log.borrow_mut().push("item_dispose".to_string());
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct MockMenu {
    log: Log,
}

impl MenuPeer for MockMenu {
    fn set_items(&self, items: &[Rc<dyn MenuItemPeer>]) {
        self.log
            .borrow_mut()
            .push(format!("menu_items:{}", items.len()));
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct MockMenuBarItem {
    log: Log,
}

impl MenuBarItemPeer for MockMenuBarItem {
    fn set_text(&self, text: &str) {
        self.log.borrow_mut().push(format!("bar_item_text:{text}"));
    }
    fn set_submenu(&self, submenu: Option<Rc<dyn MenuPeer>>) {
        let entry = match submenu {
            Some(_) => "bar_item_submenu",
            None => "bar_item_submenu:none",
        };
        self.log.borrow_mut().push(entry.to_string());
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct MockMenuBar {
    log: Log,
}

impl MenuBarPeer for MockMenuBar {
    fn set_items(&self, items: &[Rc<dyn MenuBarItemPeer>]) {
        self.log
            .borrow_mut()
            .push(format!("bar_items:{}", items.len()));
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Default)]
struct MockFactory {
    log: Log,
    created: RefCell<Vec<&'static str>>,
    dropdowns: RefCell<Vec<Rc<MockDropdown>>>,
    tab_views: RefCell<Vec<Rc<MockTabView>>>,
    menu_items: RefCell<Vec<Rc<MockMenuItem>>>,
}

impl MockFactory {
    fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
    fn created(&self, control: &str) -> usize {
        self.created
            .borrow()
            .iter()
            .filter(|c| **c == control)
            .count()
    }
}

impl NativePeerFactory for MockFactory {
    fn backend_name(&self) -> &'static str {
        "mock"
    }
    fn create_dropdown(&self) -> Rc<dyn DropdownPeer> {
        self.created.borrow_mut().push("Dropdown");
        let peer = Rc::new(MockDropdown {
            log: self.log.clone(),
            on_change: RefCell::new(None),
        });
        self.dropdowns.borrow_mut().push(peer.clone());
        peer
    }
    fn create_scroll_view(&self) -> Rc<dyn ScrollViewPeer> {
        self.created.borrow_mut().push("ScrollView");
        Rc::new(MockScrollView {
            log: self.log.clone(),
        })
    }
    fn create_tab_view(&self) -> Rc<dyn TabViewPeer> {
        self.created.borrow_mut().push("TabView");
        let peer = Rc::new(MockTabView {
            log: self.log.clone(),
            on_select: RefCell::new(None),
            reenter: RefCell::new(None),
            queue_nested: Cell::new(false),
            rebuilding: Cell::new(false),
            headers_moved: RefCell::new(None),
            reenter_select: RefCell::new(None),
        });
        self.tab_views.borrow_mut().push(peer.clone());
        peer
    }
    fn create_menu_item(&self) -> Rc<dyn MenuItemPeer> {
        self.created.borrow_mut().push("MenuItem");
        let peer = Rc::new(MockMenuItem {
            log: self.log.clone(),
            on_select: RefCell::new(None),
        });
        self.menu_items.borrow_mut().push(peer.clone());
        peer
    }
    fn create_menu(&self) -> Rc<dyn MenuPeer> {
        self.created.borrow_mut().push("Menu");
        Rc::new(MockMenu {
            log: self.log.clone(),
        })
    }
    fn create_menu_bar_item(&self) -> Rc<dyn MenuBarItemPeer> {
        self.created.borrow_mut().push("MenuBarItem");
        Rc::new(MockMenuBarItem {
            log: self.log.clone(),
        })
    }
    fn create_menu_bar(&self) -> Rc<dyn MenuBarPeer> {
        self.created.borrow_mut().push("MenuBar");
        Rc::new(MockMenuBar {
            log: self.log.clone(),
        })
    }
}

fn install_mock() -> Rc<MockFactory> {
    let factory = Rc::new(MockFactory::default());
    register_native_peer_factory(factory.clone());
    factory
}

fn realize(node: &dyn UIElementExt) {
    node.measure(Size {
        width: 200.0,
        height: 100.0,
    });
}

fn recorder<T: Clone + 'static>() -> (Rc<RefCell<Vec<T>>>, Box<dyn Fn(T)>) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    (
        seen,
        Box::new(move |value: T| sink.borrow_mut().push(value)),
    )
}

fn dropdown_item(text: &str) -> Rc<dyn DropdownItemExt> {
    let item = DropdownItem::new();
    item.set_text(text);
    item
}

fn tab(header: &str) -> Rc<dyn TabViewItemExt> {
    let item = TabViewItem::new();
    item.set_header(header);
    item
}

#[test]
fn dropdown_pushes_items_before_selection_and_drops_echoes() {
    let factory = install_mock();
    let dropdown = Dropdown::new();
    dropdown.add(dropdown_item("Small"));
    dropdown.add(dropdown_item("Large"));
    let (seen, sink) = recorder();
    dropdown.set_on_selected_index_change(sink);
    assert_eq!(
        factory.created("Dropdown"),
        0,
        "no peer before hosted layout"
    );

    realize(dropdown.as_ref());
    realize(dropdown.as_ref());
    assert_eq!(factory.created("Dropdown"), 1);
    assert_eq!(
        factory.take_log(),
        [
            "items:Small,Large",
            "selected:0",
            "enabled:true",
            "on_change:true"
        ]
    );

    // A list change re-pushes the texts and then the stored selection.
    dropdown.add(dropdown_item("Huge"));
    assert_eq!(factory.take_log(), ["items:Small,Large,Huge", "selected:0"]);

    // A user selection is stored, notified once and exposed as the accessibility value.
    let peer = factory.dropdowns.borrow()[0].clone();
    fire(&peer.on_change, 1);
    fire(&peer.on_change, 1);
    assert_eq!(
        *seen.borrow(),
        [1],
        "an echo of the stored index is dropped"
    );
    let value = dropdown
        .intrinsic_accessibility_semantics()
        .and_then(|semantics| semantics.value);
    assert_eq!(value.as_deref(), Some("Large"));

    // Programmatic selection is pushed, not notified.
    dropdown.set_selected_index(2);
    assert_eq!(factory.take_log(), ["selected:2"]);
    assert_eq!(*seen.borrow(), [1]);

    // After the owner is gone a stale native event is a no-op.
    drop(dropdown);
    assert_eq!(factory.take_log(), ["dispose"]);
    fire(&peer.on_change, 0);
    assert_eq!(*seen.borrow(), [1]);
    clear_native_peer_factory();
}

#[test]
fn scroll_view_pushes_axes_then_content_and_retires_content_on_unmount() {
    let factory = install_mock();
    let unrealized = ScrollView::new();
    unrealized.set_content(VerticalLayout::new());
    let unrealized_element: Rc<dyn UIElementExt> = unrealized.clone();
    crate::ui::unmount_subtree(&unrealized_element);
    assert_eq!(
        factory.created("ScrollView"),
        0,
        "an unrealized ScrollView neither realizes nor retires anything on unmount"
    );

    let scroll_view = ScrollView::new();
    let first: Rc<dyn UIElementExt> = VerticalLayout::new();
    scroll_view.set_horizontal_scroll_enabled(true);
    scroll_view.set_content(first.clone());
    realize(scroll_view.as_ref());
    let first_entry = format!("content:{:p}:true", Rc::as_ptr(&first) as *const ());
    assert_eq!(
        factory.take_log(),
        ["horizontal:true", "vertical:true", first_entry.as_str()]
    );

    let second: Rc<dyn UIElementExt> = VerticalLayout::new();
    scroll_view.set_content(second.clone());
    let second_entry = format!("content:{:p}:true", Rc::as_ptr(&second) as *const ());
    assert_eq!(factory.take_log(), [second_entry]);
    assert!(Rc::ptr_eq(&scroll_view.content().unwrap(), &second));

    let element: Rc<dyn UIElementExt> = scroll_view.clone();
    crate::ui::unmount_subtree(&element);
    assert_eq!(factory.take_log(), ["unmount_content"]);
    clear_native_peer_factory();
}

#[test]
fn tab_view_owns_the_selection_policy_and_reports_each_change_once() {
    let factory = install_mock();
    let tab_view = TabView::new();
    let items: Vec<Rc<dyn TabViewItemExt>> = ["a", "b", "c", "d"].map(tab).to_vec();
    for item in &items {
        tab_view.add(item.clone());
    }
    let (seen, sink) = recorder();
    tab_view.set_on_selected_index_change(sink);
    realize(tab_view.as_ref());
    assert_eq!(factory.created("TabView"), 1);
    assert_eq!(factory.take_log(), ["items:a,b,c,d:true", "selected:0"]);
    let peer = factory.tab_views.borrow()[0].clone();

    // A user selection: stored, shown and reported once; its echo is dropped.
    fire(&peer.on_select, 2);
    fire(&peer.on_select, 2);
    assert_eq!(factory.take_log(), ["selected:2"]);
    assert_eq!(*seen.borrow(), [2]);
    assert_eq!(tab_view.selected_index(), 2);

    // Removing an earlier tab keeps the selected tab by identity; its index shifts once.
    ListExt::remove_at(&*tab_view, 0);
    assert_eq!(factory.take_log(), ["items:b,c,d:true", "selected:1"]);
    assert_eq!(*seen.borrow(), [2, 1]);

    // Removing the selected last tab selects the new last tab.
    fire(&peer.on_select, 2);
    ListExt::remove_at(&*tab_view, 2);
    assert_eq!(tab_view.selected_index(), 1);
    assert_eq!(*seen.borrow(), [2, 1, 2, 1]);

    // Removing the selected middle tab selects the tab now at its index: same index, no report.
    tab_view.add(tab("e"));
    factory.take_log();
    ListExt::remove_at(&*tab_view, 1);
    assert_eq!(factory.take_log(), ["items:b,e:true", "selected:1"]);
    assert_eq!(
        *seen.borrow(),
        [2, 1, 2, 1],
        "unchanged index is not reported"
    );

    // A programmatic selection is pushed, not reported.
    tab_view.set_selected_index(0);
    assert_eq!(factory.take_log(), ["selected:0"]);
    assert_eq!(seen.borrow().len(), 4);

    // A header change of a displayed item reaches its tab by index; an equal one is a no-op.
    let e = tab_view.to_vec()[1].clone();
    e.set_header("E");
    e.set_header("E");
    assert_eq!(factory.take_log(), ["header:1:E"]);
    clear_native_peer_factory();
}

/// Issue #449: showing a clicked or accessibility-selected tab runs focus handlers of the page it
/// hides. A tab they select wins and nothing is reported for the superseded one; a tab they add
/// leaves the selection standing, and it is reported once.
#[test]
fn a_selection_made_while_showing_the_selected_tab_wins() {
    let factory = install_mock();
    for through_accessibility in [false, true] {
        for (chosen, expected, reports) in [
            (Some(2), 2, vec![]),
            (Some(0), 0, vec![]),
            (None, 1, vec![1]),
        ] {
            let tab_view = TabView::new();
            for header in ["a", "b", "c"] {
                tab_view.add(tab(header));
            }
            let (seen, sink) = recorder();
            tab_view.set_on_select(sink);
            realize(tab_view.as_ref());
            let peer = factory.tab_views.borrow().last().unwrap().clone();
            factory.take_log();
            let weak = Rc::downgrade(&tab_view);
            *peer.reenter_select.borrow_mut() = Some(Box::new(move || {
                let tab_view = weak.upgrade().unwrap();
                assert_eq!(tab_view.selected_index(), 1, "stored before it is shown");
                match chosen {
                    Some(index) => tab_view.set_selected_index(index),
                    None => tab_view.add(tab("d")),
                }
            }));
            if through_accessibility {
                let id = tab_view.__accessibility_owned_nodes()[1].id;
                tab_view.__perform_owned_accessibility_action(
                    id,
                    crate::accessibility::AccessibilityAction::Select,
                );
            } else {
                fire(&peer.on_select, 1);
            }
            assert_eq!(tab_view.selected_index(), expected);
            assert_eq!(
                factory.take_log().last().unwrap(),
                &format!("selected:{expected}")
            );
            assert_eq!(*seen.borrow(), reports);
        }
    }
    clear_native_peer_factory();
}

/// Issue #449: a native TabView is a TabList whose tabs carry their header, selection and place;
/// the selected page's nested host follows them. Selecting a tab through accessibility takes the
/// path of a click.
#[test]
fn tab_view_exposes_its_tabs_and_selects_them_like_a_click() {
    use crate::accessibility::{
        AccessibilityAction, AccessibilityChildBehavior, AccessibilityHostedAnchor,
        AccessibilityRole, AccessibilityRuntime,
    };
    use crate::base::Rect;
    use crate::layout::Visibility;
    let factory = install_mock();
    let tab_view = TabView::new();
    for header in ["a", "b", "c"] {
        tab_view.add(tab(header));
    }
    let (seen, sink) = recorder();
    tab_view.set_on_select(sink);
    realize(tab_view.as_ref());
    let root = VerticalLayout::new();
    root.children()
        .add(tab_view.clone() as Rc<dyn UIElementExt>);
    let root: Rc<dyn UIElementExt> = root;
    let owner: Rc<dyn UIElementExt> = tab_view.clone();
    let runtime = AccessibilityRuntime::new();
    let tabs = |runtime: &AccessibilityRuntime| {
        let snapshot = runtime.rebuild(&root);
        assert_eq!(snapshot.roots[0].semantics.role, AccessibilityRole::TabList);
        let tabs = snapshot.roots[0].children.clone();
        assert!(
            tabs.iter()
                .all(|tab| tab.semantics.role == AccessibilityRole::Tab)
        );
        tabs
    };
    let state = |runtime: &AccessibilityRuntime| {
        tabs(runtime)
            .iter()
            .map(|tab| {
                (
                    tab.semantics.label.clone().unwrap(),
                    tab.semantics.state.selected == Some(true),
                )
            })
            .collect::<Vec<_>>()
    };
    let row = |entries: &[(&str, bool)]| {
        entries
            .iter()
            .map(|(label, selected)| (label.to_string(), *selected))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        state(&runtime),
        row(&[("a", true), ("b", false), ("c", false)])
    );
    let before = tabs(&runtime);
    assert_eq!(
        before[1].bounds_in_root,
        Rect {
            x: 60.0,
            y: 5.0,
            width: 50.0,
            height: 20.0
        }
    );
    assert_eq!(before[2].bounds_in_root.width, 0.0, "not placed");

    // The place of a tab goes through the TabView's own offset and presentation transform.
    root.arrange(Rect {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 300.0,
    });
    tab_view.arrange(Rect {
        x: 7.0,
        y: 30.0,
        width: 400.0,
        height: 200.0,
    });
    tab_view.set_transform_origin(crate::ui::UnitPoint { x: 0.0, y: 0.0 });
    tab_view.set_visual_transform(crate::ui::VisualTransform::new(
        crate::base::Vector { x: 0.0, y: 0.0 },
        2.0,
        0.0,
    ));
    assert_eq!(
        tabs(&runtime)[1].bounds_in_root,
        Rect {
            x: 7.0 + 2.0 * 60.0,
            y: 30.0 + 2.0 * 5.0,
            width: 100.0,
            height: 40.0
        }
    );

    // A peer that places its headers later asks for one refresh.
    struct CountingHost(Cell<usize>);
    impl crate::accessibility::AccessibilityHost for CountingHost {
        fn request_accessibility_update(&self) {
            self.0.set(self.0.get() + 1);
        }
    }
    let host = Rc::new(CountingHost(Cell::new(0)));
    root.set_accessibility_host(Some(host.clone()));
    let peer = tab_view.__tab_view_peer();
    let mock = peer.as_any().downcast_ref::<MockTabView>().unwrap();
    (mock.headers_moved.borrow().as_ref().expect("installed"))();
    assert_eq!(host.0.get(), 1);
    assert_eq!(
        runtime.hosted_anchor(&owner),
        Some(AccessibilityHostedAnchor {
            parent: Some(owner.accessibility_id()),
            index: 3
        }),
        "the page follows every tab"
    );

    // Selecting shows the tab, then reports it once; the selected tab is not reported again.
    factory.take_log();
    assert!(runtime.dispatch_action(before[1].id, AccessibilityAction::Select));
    assert!(runtime.dispatch_action(before[1].id, AccessibilityAction::Activate));
    assert!(!runtime.dispatch_action(before[1].id, AccessibilityAction::Focus));
    assert_eq!(factory.take_log(), ["selected:1"]);
    assert_eq!(*seen.borrow(), [1]);

    // Identity survives a rename and a reorder.
    let items = tab_view.to_vec();
    items[0].set_header("A");
    let first = ListExt::remove_at(&*tab_view, 0);
    tab_view.add(first);
    assert_eq!(
        state(&runtime),
        row(&[("b", true), ("c", false), ("A", false)])
    );
    assert_eq!(tabs(&runtime)[2].id, before[0].id);

    // A disabled TabView disables its tabs.
    let mut semantics = tab_view.intrinsic_accessibility_semantics().unwrap();
    semantics.state.disabled = true;
    tab_view.set_intrinsic_accessibility_semantics(semantics.clone());
    assert!(tabs(&runtime)[1].semantics.state.disabled);
    assert!(!runtime.dispatch_action(before[2].id, AccessibilityAction::Select));
    semantics.state.disabled = false;
    tab_view.set_intrinsic_accessibility_semantics(semantics);

    // A handler that removes the tab while it is being selected; late actions are refused.
    let weak = Rc::downgrade(&tab_view);
    tab_view.set_on_select(Box::new(move |index| {
        if let Some(tab_view) = weak.upgrade() {
            ListExt::remove_at(&*tab_view, index);
        }
    }));
    assert!(runtime.dispatch_action(before[2].id, AccessibilityAction::Select));
    assert!(!runtime.dispatch_action(before[2].id, AccessibilityAction::Select));

    // Hidden, collapsed and `Ignore` expose neither the tabs nor the page.
    tab_view.set_accessibility_hidden(true);
    assert!(runtime.rebuild(&root).roots.is_empty());
    assert_eq!(runtime.hosted_anchor(&owner), None);
    assert!(!runtime.dispatch_action(before[0].id, AccessibilityAction::Select));
    tab_view.set_accessibility_hidden(false);
    tab_view.set_accessibility_children(AccessibilityChildBehavior::Ignore);
    assert!(tabs(&runtime).is_empty());
    assert_eq!(runtime.hosted_anchor(&owner), None);
    tab_view.set_accessibility_children(AccessibilityChildBehavior::Automatic);
    tab_view.set_visibility(Visibility::Collapsed);
    assert!(runtime.rebuild(&root).roots.is_empty());
    assert_eq!(runtime.hosted_anchor(&owner), None);
    assert!(!runtime.dispatch_action(before[0].id, AccessibilityAction::Select));
    clear_native_peer_factory();
}

/// Native TabView has no add/close affordance (Issue #334): its peer only reports selection, and
/// a selection event arriving after the TabView is gone is a no-op.
#[test]
fn tab_view_stale_native_selection_is_a_no_op() {
    let factory = install_mock();
    let tab_view = TabView::new();
    tab_view.add(tab("a"));
    tab_view.add(tab("b"));
    let (seen, sink) = recorder();
    tab_view.set_on_select(sink);
    realize(tab_view.as_ref());
    let peer = factory.tab_views.borrow()[0].clone();
    drop(tab_view);
    fire(&peer.on_select, 1);
    assert!(seen.borrow().is_empty(), "stale native events are no-ops");
    clear_native_peer_factory();
}

/// A list change made reentrantly from inside a peer push (a removed tab's content `on_unmount`
/// hook removing another tab) is pushed, and only the outermost push applies the final selection
/// and reports it once (§6 last-write-wins).
#[test]
fn tab_view_reentrant_list_change_applies_the_latest_selection_once() {
    let factory = install_mock();
    let tab_view = TabView::new();
    for header in ["a", "b", "c", "d"] {
        tab_view.add(tab(header));
    }
    let (seen, sink) = recorder();
    tab_view.set_on_selected_index_change(sink);
    realize(tab_view.as_ref());
    let peer = factory.tab_views.borrow()[0].clone();
    fire(&peer.on_select, 3);
    factory.take_log();

    let weak = Rc::downgrade(&tab_view);
    *peer.reenter.borrow_mut() = Some(Box::new(move || {
        if let Some(tab_view) = weak.upgrade() {
            ListExt::remove_at(&*tab_view, 0);
        }
    }));
    ListExt::remove_at(&*tab_view, 1);
    assert_eq!(
        factory.take_log(),
        ["items:a,c,d:true", "items:c,d:true", "selected:1"],
        "the inner push only updates the list; the outer one applies the final selection"
    );
    assert_eq!(tab_view.selected_index(), 1, "d stays selected by identity");
    assert_eq!(
        *seen.borrow(),
        [3, 1],
        "reported once, with the final index"
    );
    clear_native_peer_factory();
}

#[test]
fn menus_realize_item_peers_on_demand_and_route_selection_through_core() {
    let factory = install_mock();
    let menu = Menu::new();
    let item = MenuItem::new();
    item.set_text("Open");
    item.set_shortcut("o");
    let selected = Rc::new(Cell::new(0));
    let counter = selected.clone();
    item.set_on_select(Box::new(move || counter.set(counter.get() + 1)));
    menu.add(item.clone());
    assert!(
        factory.created.borrow().is_empty(),
        "a logical menu needs no backend until shown natively"
    );

    let menu_peer = __menu_peer_of(&*menu);
    let again = __menu_peer_of(&*menu);
    assert!(std::ptr::addr_eq(
        Rc::as_ptr(&menu_peer),
        Rc::as_ptr(&again)
    ));
    assert_eq!(factory.created("Menu"), 1, "realized once");
    assert_eq!(factory.created("MenuItem"), 1);
    assert_eq!(
        factory.take_log(),
        [
            "item_text:Open",
            "item_shortcut:o",
            "item_enabled:true",
            "menu_items:1"
        ]
    );

    // Later changes reach the realized peers.
    item.set_enabled(false);
    menu.add(MenuItem::new());
    assert_eq!(
        factory.take_log(),
        [
            "item_enabled:false",
            "item_text:",
            "item_enabled:true",
            "menu_items:2"
        ]
    );

    // A native activation runs Core's `select`, which runs `on_select`.
    let item_peer = factory.menu_items.borrow()[0].clone();
    fire(&item_peer.on_select, ());
    item.select();
    assert_eq!(selected.get(), 2);

    // Dropping the last owner disposes the item peer; a stale activation is a no-op.
    menu.clear();
    factory.take_log();
    drop(item);
    assert_eq!(factory.take_log(), ["item_dispose"]);
    fire(&item_peer.on_select, ());
    assert_eq!(selected.get(), 2);
    clear_native_peer_factory();
}

#[test]
fn menu_bar_realizes_entries_and_their_submenus() {
    let factory = install_mock();
    let bar = MenuBar::new();
    let file = MenuBarItem::new();
    file.set_text("File");
    let submenu = Menu::new();
    submenu.add(MenuItem::new());
    file.set_submenu(submenu);
    bar.add(file.clone());

    let _peer = __menu_bar_peer_of(&*bar);
    assert_eq!(
        factory.take_log(),
        [
            "bar_item_text:File",
            "item_text:",
            "item_enabled:true",
            "menu_items:1",
            "bar_item_submenu",
            "bar_items:1"
        ]
    );
    file.set_text("Datei");
    ListExt::remove(&*bar, &(file.clone() as Rc<dyn MenuBarItemExt>));
    assert_eq!(factory.take_log(), ["bar_item_text:Datei", "bar_items:0"]);
    clear_native_peer_factory();
}

/// Issue #326: a `Menu` is the submenu of one live `MenuBarItem`, whether or not the entries are
/// realized, and a replaced or dropped entry frees it.
#[test]
fn a_menu_is_the_submenu_of_one_menu_bar_item() {
    fn rejected(action: impl FnOnce()) {
        let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action))
            .expect_err("a submenu in use must be rejected");
        let message = error.downcast_ref::<String>().expect("message");
        assert!(
            message
                .contains("this `Menu` is already set as the `submenu` of another `MenuBarItem`"),
            "{message}"
        );
    }

    let factory = install_mock();
    for realized in [false, true] {
        let (first, second) = (MenuBarItem::new(), MenuBarItem::new());
        let (shared, kept) = (Menu::new(), Menu::new());
        first.set_submenu(shared.clone());
        second.set_submenu(kept.clone());
        let bar = MenuBar::new();
        if realized {
            bar.add(first.clone());
            bar.add(second.clone());
            __menu_bar_peer_of(&*bar);
        }
        factory.take_log();

        rejected(|| second.set_submenu(shared.clone()));
        first.set_submenu(shared.clone());
        assert!(factory.take_log().is_empty(), "realized={realized}");
        rejected(|| first.set_submenu(kept.clone()));

        // Replacing frees the previous menu; the same menu can be a context menu meanwhile.
        let target = crate::ui::Rectangle::new();
        target.set_context_menu(Some(shared.clone()));
        first.set_submenu(Menu::new());
        second.set_submenu(shared.clone());
        first.set_submenu(kept);
        factory.take_log();

        // So does the end of the entry, which detaches the native submenu.
        bar.clear();
        factory.take_log();
        drop(second);
        let expected: &[&str] = if realized {
            &["bar_item_submenu:none"]
        } else {
            &[]
        };
        assert_eq!(factory.take_log(), expected);
        MenuBarItem::new().set_submenu(shared);
    }
    clear_native_peer_factory();
}

/// Drives `reconcile_ordered_peers` against an append/remove-only "native" list and returns the
/// resulting native order plus how many removals it needed.
fn reconcile_into(native: &RefCell<Vec<Rc<str>>>, old: &[Rc<str>], new: &[Rc<str>]) -> usize {
    let removals = Cell::new(0);
    crate::ui::native::reconcile_ordered_peers(
        old,
        new,
        |removed| {
            removals.set(removals.get() + 1);
            native.borrow_mut().retain(|e| !Rc::ptr_eq(e, removed));
        },
        |added| native.borrow_mut().push(added.clone()),
    );
    removals.get()
}

#[test]
fn ordered_peer_reconcile_matches_the_pushed_order() {
    let (a, b, c, x): (Rc<str>, Rc<str>, Rc<str>, Rc<str>) =
        (Rc::from("A"), Rc::from("B"), Rc::from("C"), Rc::from("X"));
    let names = |native: &RefCell<Vec<Rc<str>>>| {
        native
            .borrow()
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
    };
    let native = RefCell::new(Vec::new());
    let mut current: Vec<Rc<str>> = Vec::new();
    let mut push = |next: Vec<Rc<str>>| {
        let removals = reconcile_into(&native, &current, &next);
        current = next;
        removals
    };

    // Appending keeps the kept entries in place (no removals).
    assert_eq!(push(vec![a.clone(), b.clone()]), 0);
    assert_eq!(names(&native), ["A", "B"]);
    // An insertion before a kept entry (the review case `[A,B] -> insert(0, X)`).
    push(vec![x.clone(), a.clone(), b.clone()]);
    assert_eq!(names(&native), ["X", "A", "B"]);
    // A removal in the middle only removes that entry.
    assert_eq!(push(vec![x.clone(), b.clone()]), 1);
    assert_eq!(names(&native), ["X", "B"]);
    // A reorder of kept entries, plus an append.
    push(vec![b.clone(), x.clone(), c.clone()]);
    assert_eq!(names(&native), ["B", "X", "C"]);
    // Removing the head while appending: the rest stays a prefix.
    assert_eq!(push(vec![x.clone(), c.clone(), a.clone()]), 1);
    assert_eq!(names(&native), ["X", "C", "A"]);
    push(Vec::new());
    assert!(native.borrow().is_empty());
}

/// Runs `action`, which must panic with the duplicate-item diagnostic for `owner`.
fn expect_duplicate_panic(owner: &str, action: impl FnOnce()) {
    let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action))
        .expect_err("a duplicate item must be rejected");
    let message = error
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| error.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default();
    assert!(
        message.contains(&format!("already in the `{owner}`'s list")),
        "diagnostic names the list: {message}"
    );
}

#[test]
fn duplicate_items_are_rejected_before_any_change() {
    let factory = install_mock();

    // Menu: `add` and `insert` of an item already present (review case: add twice, remove once).
    let menu = Menu::new();
    let item = MenuItem::new();
    menu.add(item.clone());
    __menu_peer_of(&*menu);
    factory.take_log();
    expect_duplicate_panic("Menu", || menu.add(item.clone()));
    expect_duplicate_panic("Menu", || ListExt::insert(&*menu, 0, item.clone()));
    assert_eq!(menu.len(), 1, "the list is unchanged");
    assert!(factory.take_log().is_empty(), "nothing was pushed");
    assert!(ListExt::remove(
        &*menu,
        &(item.clone() as Rc<dyn MenuItemExt>)
    ));
    assert!(menu.is_empty());
    // After removal, the same item can be inserted again.
    ListExt::insert(&*menu, 0, item.clone());
    assert_eq!(menu.len(), 1);

    // MenuBar.
    let menu_bar = MenuBar::new();
    let bar_item = MenuBarItem::new();
    menu_bar.add(bar_item.clone());
    __menu_bar_peer_of(&*menu_bar);
    factory.take_log();
    expect_duplicate_panic("MenuBar", || {
        ListExt::insert(&*menu_bar, 1, bar_item.clone())
    });
    assert_eq!(menu_bar.len(), 1);
    assert!(factory.take_log().is_empty());

    // TabView: `add`, `insert` and a `set_children` list holding one item twice.
    let tab_view = TabView::new();
    realize(&*tab_view);
    let first = TabViewItem::new();
    let second = TabViewItem::new();
    tab_view.set_children(vec![first.clone(), second.clone()]);
    factory.take_log();
    expect_duplicate_panic("TabView", || tab_view.add(first.clone()));
    expect_duplicate_panic("TabView", || ListExt::insert(&*tab_view, 0, second.clone()));
    expect_duplicate_panic("TabView", || {
        tab_view.set_children(vec![first.clone(), first.clone()])
    });
    assert_eq!(tab_view.len(), 2, "the tabs are unchanged");
    assert!(factory.take_log().is_empty());
    clear_native_peer_factory();
}

#[test]
fn ordered_peer_reconcile_never_slices_out_of_range() {
    // A list that breaks the distinct-items contract must not panic in the helper: it takes the
    // full-rebuild path (review case `old = [a, a]`, `new = [a]`).
    let a: Rc<str> = Rc::from("A");
    let native = RefCell::new(vec![a.clone(), a.clone()]);
    reconcile_into(&native, &[a.clone(), a.clone()], &[a.clone()]);
    assert_eq!(native.borrow().len(), 1);
}

/// Asserts that `action` panics with the Issue #323 foreign-owner diagnostic for `item` / `parent`.
fn expect_foreign_owner_panic(item: &str, parent: &str, action: impl FnOnce()) {
    let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action))
        .expect_err("an item owned by another parent must be rejected");
    let message = error
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| error.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default();
    assert!(
        message.contains(&format!(
            "this `{item}` already belongs to another `{parent}`"
        )) && message.contains("`remove`, `remove_at` or `clear`"),
        "diagnostic names the item, the parent and the way out: {message}"
    );
}

fn as_menu_item(item: &Rc<MenuItem>) -> Rc<dyn MenuItemExt> {
    item.clone()
}

#[test]
fn menu_item_in_two_unrealized_menus_is_rejected_without_side_effects() {
    let factory = install_mock();
    let a = Menu::new();
    let b = Menu::new();
    let item = MenuItem::new();
    a.add(item.clone());
    expect_foreign_owner_panic("MenuItem", "Menu", || b.add(item.clone()));
    expect_foreign_owner_panic("MenuItem", "Menu", || ListExt::insert(&*b, 0, item.clone()));
    assert_eq!(a.len(), 1, "A keeps the item");
    assert!(b.is_empty(), "B is unchanged");
    assert_eq!(factory.created("MenuItem"), 0, "no peer was realized");
    assert_eq!(factory.created("Menu"), 0);
    assert!(factory.take_log().is_empty(), "nothing was pushed");

    // Unrealized move: remove from A, then B accepts it.
    assert!(ListExt::remove(&*a, &as_menu_item(&item)));
    b.add(item.clone());
    assert_eq!(b.len(), 1);
    // The lease now belongs to B: A cannot take it back.
    expect_foreign_owner_panic("MenuItem", "Menu", || a.add(item.clone()));
    assert!(a.is_empty());
    clear_native_peer_factory();
}

#[test]
fn realized_menu_item_moves_only_after_removal_and_keeps_its_one_peer() {
    let factory = install_mock();
    let a = Menu::new();
    let b = Menu::new();
    let item = MenuItem::new();
    let (selected, sink) = recorder::<()>();
    item.set_on_select(Box::new(move || sink(())));
    a.add(item.clone());
    __menu_peer_of(&*a);
    __menu_peer_of(&*b);
    assert_eq!(factory.created("MenuItem"), 1);
    factory.take_log();

    expect_foreign_owner_panic("MenuItem", "Menu", || b.add(item.clone()));
    assert_eq!((a.len(), b.len()), (1, 0));
    assert!(factory.take_log().is_empty(), "no native change");

    // remove_at → add: A's native detach is pushed before B's attach; the peer is reused.
    let removed = ListExt::remove_at(&*a, 0);
    assert!(Rc::ptr_eq(&removed, &as_menu_item(&item)));
    b.add(item.clone());
    assert_eq!(factory.take_log(), ["menu_items:0", "menu_items:1"]);
    assert_eq!(
        factory.created("MenuItem"),
        1,
        "the item's peer is never recreated"
    );

    // The native activation still reaches the item once.
    let peer = factory.menu_items.borrow()[0].clone();
    fire(&peer.on_select, ());
    assert_eq!(selected.borrow().len(), 1);

    // Repeated removal is a no-op and does not release B's lease on someone else's behalf.
    assert!(!ListExt::remove(&*a, &as_menu_item(&item)));
    expect_foreign_owner_panic("MenuItem", "Menu", || a.add(item.clone()));

    // clear releases too.
    ListExt::clear(&*b);
    factory.take_log();
    a.add(item.clone());
    assert_eq!(factory.take_log(), ["menu_items:1"]);

    // Same-list duplicates keep their own diagnostic.
    expect_duplicate_panic("Menu", || a.add(item.clone()));

    // Dropping the item disposes its peer once; the stale native callback is a no-op.
    ListExt::clear(&*a);
    drop(removed);
    drop(item);
    assert_eq!(
        factory
            .take_log()
            .iter()
            .filter(|entry| *entry == "item_dispose")
            .count(),
        1
    );
    fire(&peer.on_select, ());
    assert_eq!(selected.borrow().len(), 1, "stale callback does nothing");
    clear_native_peer_factory();
}

#[test]
fn dropped_menu_frees_its_items() {
    let _factory = install_mock();
    let item = MenuItem::new();
    {
        let a = Menu::new();
        a.add(item.clone());
    }
    let b = Menu::new();
    b.add(item.clone());
    assert_eq!(b.len(), 1);
    clear_native_peer_factory();
}

#[test]
fn menu_bar_item_belongs_to_one_menu_bar() {
    let factory = install_mock();
    let a = MenuBar::new();
    let b = MenuBar::new();
    let entry = MenuBarItem::new();
    a.add(entry.clone());
    expect_foreign_owner_panic("MenuBarItem", "MenuBar", || b.add(entry.clone()));
    __menu_bar_peer_of(&*a);
    __menu_bar_peer_of(&*b);
    factory.take_log();
    expect_foreign_owner_panic("MenuBarItem", "MenuBar", || {
        ListExt::insert(&*b, 0, entry.clone())
    });
    assert_eq!((a.len(), b.len()), (1, 0));
    assert!(factory.take_log().is_empty());

    let entry_dyn: Rc<dyn MenuBarItemExt> = entry.clone();
    assert!(ListExt::remove(&*a, &entry_dyn));
    b.add(entry.clone());
    assert_eq!(factory.take_log(), ["bar_items:0", "bar_items:1"]);
    assert_eq!(factory.created("MenuBarItem"), 1);
    clear_native_peer_factory();
}

#[test]
fn tab_view_item_belongs_to_one_tab_view() {
    let factory = install_mock();
    let a = TabView::new();
    let b = TabView::new();
    realize(&*a);
    realize(&*b);
    let shared = TabViewItem::new();
    shared.set_header("Shared");
    let kept = TabViewItem::new();
    kept.set_header("Kept");
    a.set_children(vec![kept.clone(), shared.clone()]);
    a.set_selected_index(1);
    let other = TabViewItem::new();
    other.set_header("Other");
    b.add(other.clone());
    factory.take_log();

    expect_foreign_owner_panic("TabViewItem", "TabView", || b.add(shared.clone()));
    expect_foreign_owner_panic("TabViewItem", "TabView", || {
        ListExt::insert(&*b, 0, shared.clone())
    });
    // set_children with one conflicting tab among new ones is rejected as a whole.
    let fresh = TabViewItem::new();
    expect_foreign_owner_panic("TabViewItem", "TabView", || {
        b.set_children(vec![fresh.clone(), shared.clone()])
    });
    assert_eq!(b.len(), 1);
    assert_eq!(b.selected_index(), 0);
    assert!(
        factory.take_log().is_empty(),
        "no list, selection or native change"
    );
    // A's listener still reaches A's peer, and the rejected fresh tab got none.
    shared.set_header("Shared2");
    assert_eq!(factory.take_log(), ["header:1:Shared2"]);
    assert_eq!(a.selected_index(), 1);
    fresh.set_header("Fresh");
    assert!(factory.take_log().is_empty());
    // The rejected fresh tab is still free to join B.
    b.add(fresh.clone());
    factory.take_log();

    // Move: remove from A (content retired first), then B accepts it.
    let shared_dyn: Rc<dyn TabViewItemExt> = shared.clone();
    assert!(ListExt::remove(&*a, &shared_dyn));
    b.add(shared.clone());
    let log = factory.take_log();
    let detach = log.iter().position(|e| e == "items:Kept:true").unwrap();
    let attach = log
        .iter()
        .position(|e| e == "items:Other,Fresh,Shared2:true")
        .unwrap();
    assert!(detach < attach, "A's detach precedes B's attach: {log:?}");
    // The listener now points at B only.
    shared.set_header("Shared3");
    assert_eq!(factory.take_log(), ["header:2:Shared3"]);

    // set_children that drops a tab releases it and clears its listener; kept tabs keep theirs.
    b.set_children(vec![other.clone(), fresh.clone()]);
    factory.take_log();
    shared.set_header("Shared4");
    assert!(
        factory.take_log().is_empty(),
        "a removed tab notifies nobody"
    );
    other.set_header("Other2");
    assert_eq!(factory.take_log(), ["header:0:Other2"]);
    a.add(shared.clone());

    // clear releases every tab.
    ListExt::clear(&*b);
    a.add(other.clone());
    assert_eq!(a.len(), 3);
    clear_native_peer_factory();
}

/// Issue #393: the widest item decides the native fitting size, so a list change is measured again.
#[test]
fn dropdown_item_changes_invalidate_measure() {
    let _factory = install_mock();
    let dropdown = Dropdown::new();
    let root = HorizontalLayout::new();
    root.children().add(dropdown.clone());
    let root: Rc<dyn UIElementExt> = root;
    let measured = || {
        // `verify` re-runs a full pass, which would be counted too.
        crate::ui::layout_cache::set_layout_cache_verify_for_test(false);
        crate::ui::layout_root(
            &root,
            Size {
                width: 300.0,
                height: 100.0,
            },
        );
        crate::ui::layout_override_counts().measure
    };
    measured();
    assert_eq!(measured(), 0, "an unchanged pass reuses the result");
    let item = dropdown_item("Small");
    let changes: [(&str, &dyn Fn()); 5] = [
        ("add", &|| dropdown.add(item.clone())),
        ("insert", &|| {
            ListExt::insert(&*dropdown, 0, dropdown_item("Large"))
        }),
        ("remove", &|| assert!(ListExt::remove(&*dropdown, &item))),
        ("remove_at", &|| drop(ListExt::remove_at(&*dropdown, 0))),
        ("clear", &|| ListExt::clear(&*dropdown)),
    ];
    for (name, change) in changes {
        change();
        assert_ne!(measured(), 0, "{name}");
    }
    clear_native_peer_factory();
}

#[test]
fn dropdown_item_may_be_shared_by_several_dropdowns() {
    let _factory = install_mock();
    let a = Dropdown::new();
    let b = Dropdown::new();
    let item = dropdown_item("Shared");
    a.add(item.clone());
    b.add(item.clone());
    assert_eq!((a.len(), b.len()), (1, 1));
    clear_native_peer_factory();
}

#[test]
fn a_tab_cannot_be_taken_by_another_tab_view_during_its_removal_push() {
    let factory = install_mock();
    let a = TabView::new();
    let b = TabView::new();
    realize(&*a);
    realize(&*b);
    let shared = TabViewItem::new();
    a.add(shared.clone());
    // The reentrant `B.add` runs inside A's removal push, before the old detach completes.
    let rejected = Rc::new(Cell::new(false));
    {
        let b = b.clone();
        let shared = shared.clone();
        let rejected = rejected.clone();
        let peer_a = factory.tab_views.borrow()[0].clone();
        *peer_a.reenter.borrow_mut() = Some(Box::new(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.add(shared.clone())));
            rejected.set(result.is_err());
        }));
    }
    let shared_dyn: Rc<dyn TabViewItemExt> = shared.clone();
    assert!(ListExt::remove(&*a, &shared_dyn));
    assert!(
        rejected.get(),
        "the lease stays with A until its push completes"
    );
    assert!(b.is_empty());
    // After the push, the lease is free.
    b.add(shared.clone());
    assert_eq!(b.len(), 1);
    clear_native_peer_factory();
}

#[test]
fn a_reentrant_removal_keeps_the_lease_until_the_outermost_push_retired_the_tab() {
    // Review case (PR #325): A holds x and y. Removing x runs x's unmount hook inside A's push;
    // the hook removes y from A and immediately tries B.add(y). The WinUI 3 peer only queues that
    // nested list, so y's content is still hosted by A: B.add(y) must be rejected until the
    // outermost push of A has returned, and must succeed afterwards.
    let factory = install_mock();
    let a = TabView::new();
    let b = TabView::new();
    realize(&*a);
    realize(&*b);
    let x = TabViewItem::new();
    x.set_header("X");
    let y = TabViewItem::new();
    y.set_header("Y");
    a.set_children(vec![x.clone(), y.clone()]);
    let peer_a = factory.tab_views.borrow()[0].clone();
    peer_a.queue_nested.set(true);
    factory.take_log();

    let taken_during_push = Rc::new(Cell::new(None::<bool>));
    {
        let a = a.clone();
        let b = b.clone();
        let y = y.clone();
        let taken = taken_during_push.clone();
        *peer_a.reenter.borrow_mut() = Some(Box::new(move || {
            let y_dyn: Rc<dyn TabViewItemExt> = y.clone();
            assert!(ListExt::remove(&*a, &y_dyn));
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.add(y.clone())));
            taken.set(Some(result.is_ok()));
        }));
    }
    let x_dyn: Rc<dyn TabViewItemExt> = x.clone();
    assert!(ListExt::remove(&*a, &x_dyn));
    assert_eq!(
        taken_during_push.get(),
        Some(false),
        "B.add(y) is rejected while A's outermost push is still retiring y"
    );
    let log = factory.take_log();
    assert!(
        log.iter().any(|entry| entry == "queued:") && log.iter().any(|entry| entry == "retired"),
        "the nested list was only queued: {log:?}"
    );
    assert!(a.is_empty());
    assert!(b.is_empty());

    // After the outermost push both tabs are free, and y's listener no longer reaches A.
    y.set_header("Y2");
    assert!(
        factory.take_log().is_empty(),
        "a released tab notifies nobody"
    );
    b.add(y.clone());
    b.add(x.clone());
    assert_eq!(b.len(), 2);
    clear_native_peer_factory();
}
