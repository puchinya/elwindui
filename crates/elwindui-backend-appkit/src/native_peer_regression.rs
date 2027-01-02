//! Executable main-thread regression for the AppKit native peers of Issue #313 (PRs #319/#320),
//! run on a real macOS host for Issue #316.
//!
//! AppKit objects require the process main thread, while Rust's test harness runs tests on worker
//! threads, so this runs from the `native_peer_runtime` example through `application::run`.
//! Each check prints one `PASS` line; any failure panics.

use crate::native_ui::__IntoAnyView;
use crate::native_ui::tab_view::AppKitTabViewPeer;
use elwindui_core::ui::*;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{Message, msg_send};
use objc2_app_kit::{NSControl, NSMenu, NSPopUpButton, NSScrollView, NSTextView};
use objc2_foundation::{NSNotification, NSString};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The native view behind a Core control, viewed as `T`.
fn native<C: NativeControlExt + ?Sized, T: Message>(control: &Rc<C>) -> Retained<T> {
    let view = control.into_any_view().as_nsview();
    // SAFETY: each caller names the class the AppKit peer of that control creates.
    unsafe { Retained::cast_unchecked::<T>(view) }
}

/// Sends `perform:` to the control's current target without holding our own reference to the
/// target during the call, as AppKit's action dispatch does.
fn fire_target(control: &NSControl) {
    let Some(target) = control.target() else {
        return;
    };
    let raw: *const AnyObject = Retained::as_ptr(&target);
    drop(target);
    unsafe {
        let _: () = msg_send![&*raw, perform: control];
    }
}

/// Calls `selector` on `delegate` with a notification, without holding our own reference to the
/// delegate during the call.
fn fire_delegate(
    delegate: Option<Retained<AnyObject>>,
    name: &str,
    object: &AnyObject,
    text: bool,
) {
    let Some(delegate) = delegate else {
        return;
    };
    let raw: *const AnyObject = Retained::as_ptr(&delegate);
    drop(delegate);
    let note = unsafe {
        NSNotification::notificationWithName_object(&NSString::from_str(name), Some(object))
    };
    unsafe {
        if text {
            let _: () = msg_send![&*raw, textDidChange: &*note];
        } else {
            let _: () = msg_send![&*raw, controlTextDidChange: &*note];
        }
    }
}

/// A handler that releases the last owner of its own control mid-callback must neither crash nor
/// panic, and a later native event is a no-op (PR #319 review fix: `_in_flight` retains).
fn input_controls_release_themselves_mid_callback() {
    // Slider (NSSlider target).
    {
        let holder: Rc<RefCell<Option<Rc<Slider>>>> = Rc::new(RefCell::new(None));
        let fired = Rc::new(Cell::new(0_u32));
        let slider = Slider::new();
        slider.set_max(1.0);
        let ns: Retained<NSControl> = native(&slider);
        let (holder_cb, fired_cb) = (Rc::clone(&holder), Rc::clone(&fired));
        slider.set_on_value_change(Box::new(move |_| {
            fired_cb.set(fired_cb.get() + 1);
            holder_cb.borrow_mut().take();
        }));
        let weak = Rc::downgrade(&slider);
        *holder.borrow_mut() = Some(slider);
        ns.setDoubleValue(0.5);
        fire_target(&ns);
        assert_eq!(fired.get(), 1, "Slider handler fires once");
        assert!(
            weak.upgrade().is_none(),
            "Slider released by its own handler"
        );
        ns.setDoubleValue(0.25);
        fire_target(&ns);
        assert_eq!(fired.get(), 1, "a later Slider event is a no-op");
    }
    // ToggleSwitch (NSSwitch target).
    {
        let holder: Rc<RefCell<Option<Rc<ToggleSwitch>>>> = Rc::new(RefCell::new(None));
        let fired = Rc::new(Cell::new(0_u32));
        let toggle = ToggleSwitch::new();
        let ns: Retained<objc2_app_kit::NSSwitch> = native(&toggle);
        let (holder_cb, fired_cb) = (Rc::clone(&holder), Rc::clone(&fired));
        toggle.set_on_is_on_change(Box::new(move |_| {
            fired_cb.set(fired_cb.get() + 1);
            holder_cb.borrow_mut().take();
        }));
        let weak = Rc::downgrade(&toggle);
        *holder.borrow_mut() = Some(toggle);
        ns.setState(objc2_app_kit::NSControlStateValueOn);
        fire_target(&ns);
        assert_eq!(fired.get(), 1, "ToggleSwitch handler fires once");
        assert!(
            weak.upgrade().is_none(),
            "ToggleSwitch released by its own handler"
        );
        ns.setState(objc2_app_kit::NSControlStateValueOff);
        fire_target(&ns);
        assert_eq!(fired.get(), 1, "a later ToggleSwitch event is a no-op");
    }
    // TextBox and PasswordBox (NSTextField delegate).
    fn text_field<C: NativeControlExt + 'static>(
        control: Rc<C>,
        set_handler: impl FnOnce(&C, Box<dyn Fn(String)>),
        label: &str,
    ) {
        let holder: Rc<RefCell<Option<Rc<C>>>> = Rc::new(RefCell::new(None));
        let fired = Rc::new(Cell::new(0_u32));
        let field: Retained<objc2_app_kit::NSTextField> = native(&control);
        let (holder_cb, fired_cb) = (Rc::clone(&holder), Rc::clone(&fired));
        set_handler(
            &control,
            Box::new(move |_| {
                fired_cb.set(fired_cb.get() + 1);
                holder_cb.borrow_mut().take();
            }),
        );
        let weak = Rc::downgrade(&control);
        *holder.borrow_mut() = Some(control);
        let delegate = |field: &objc2_app_kit::NSTextField| unsafe {
            field
                .delegate()
                .map(|d| Retained::cast_unchecked::<AnyObject>(d))
        };
        field.setStringValue(&NSString::from_str("abc"));
        fire_delegate(
            delegate(&field),
            "NSControlTextDidChangeNotification",
            &field,
            false,
        );
        assert_eq!(fired.get(), 1, "{label} handler fires once");
        assert!(
            weak.upgrade().is_none(),
            "{label} released by its own handler"
        );
        field.setStringValue(&NSString::from_str("abcd"));
        fire_delegate(
            delegate(&field),
            "NSControlTextDidChangeNotification",
            &field,
            false,
        );
        assert_eq!(fired.get(), 1, "a later {label} event is a no-op");
    }
    text_field(TextBox::new(), |c, h| c.set_on_text_change(h), "TextBox");
    text_field(
        PasswordBox::new(),
        |c, h| c.set_on_password_change(h),
        "PasswordBox",
    );
    // TextArea (NSTextView delegate inside an NSScrollView).
    {
        let holder: Rc<RefCell<Option<Rc<TextArea>>>> = Rc::new(RefCell::new(None));
        let fired = Rc::new(Cell::new(0_u32));
        let area = TextArea::new();
        let scroll: Retained<NSScrollView> = native(&area);
        let text_view: Retained<NSTextView> = unsafe {
            Retained::cast_unchecked(scroll.documentView().expect("TextArea document view"))
        };
        let (holder_cb, fired_cb) = (Rc::clone(&holder), Rc::clone(&fired));
        area.set_on_text_change(Box::new(move |_| {
            fired_cb.set(fired_cb.get() + 1);
            holder_cb.borrow_mut().take();
        }));
        let weak = Rc::downgrade(&area);
        *holder.borrow_mut() = Some(area);
        let delegate = |tv: &NSTextView| unsafe {
            tv.delegate()
                .map(|d| Retained::cast_unchecked::<AnyObject>(d))
        };
        text_view.setString(&NSString::from_str("abc"));
        fire_delegate(
            delegate(&text_view),
            "NSTextDidChangeNotification",
            &text_view,
            true,
        );
        assert_eq!(fired.get(), 1, "TextArea handler fires once");
        assert!(
            weak.upgrade().is_none(),
            "TextArea released by its own handler"
        );
        text_view.setString(&NSString::from_str("abcd"));
        fire_delegate(
            delegate(&text_view),
            "NSTextDidChangeNotification",
            &text_view,
            true,
        );
        assert_eq!(fired.get(), 1, "a later TextArea event is a no-op");
    }
    eprintln!(
        "native_peer_runtime: PASS in_flight_self_release (Slider, ToggleSwitch, TextBox, PasswordBox, TextArea)"
    );
}

fn titles(menu: &NSMenu) -> Vec<String> {
    (0..menu.numberOfItems())
        .map(|index| {
            menu.itemAtIndex(index)
                .expect("native entry")
                .title()
                .to_string()
        })
        .collect()
}

/// The native `NSMenu` order follows the Core list after `insert(0, X)` and a reorder
/// (PR #320 review fix).
fn menu_order_follows_core_list() {
    let item = |text: &str| {
        let item = MenuItem::new();
        item.set_text(text);
        item
    };
    let menu = Menu::new();
    menu.add(item("A"));
    menu.add(item("B"));
    let ns = __menu_peer_of(&*menu)
        .as_any()
        .downcast_ref::<crate::native_ui::menu::AppKitMenuPeer>()
        .expect("AppKit menu peer")
        .ns();
    assert_eq!(titles(&ns), ["A", "B"]);
    ListExt::insert(&*menu, 0, item("X"));
    assert_eq!(titles(&ns), ["X", "A", "B"], "Menu insert(0, X)");
    let first = ListExt::remove_at(&*menu, 0);
    menu.add(first);
    assert_eq!(titles(&ns), ["A", "B", "X"], "Menu reorder");

    let bar_item = |text: &str| {
        let item = MenuBarItem::new();
        item.set_text(text);
        item.set_submenu(Menu::new());
        item
    };
    let bar = MenuBar::new();
    bar.add(bar_item("File"));
    bar.add(bar_item("Edit"));
    let bar_peer = __menu_bar_peer_of(&*bar);
    let bar_ns = bar_peer
        .as_any()
        .downcast_ref::<crate::native_ui::menu::AppKitMenuBarPeer>()
        .expect("AppKit menu bar peer")
        .inner
        .ns
        .clone();
    // Index 0 is the platform app menu the AppKit menu bar always provides.
    let user_titles = |ns: &NSMenu| titles(ns)[1..].to_vec();
    assert_eq!(user_titles(&bar_ns), ["File", "Edit"]);
    ListExt::insert(&*bar, 0, bar_item("View"));
    assert_eq!(
        user_titles(&bar_ns),
        ["View", "File", "Edit"],
        "MenuBar insert(0, X)"
    );
    let first = ListExt::remove_at(&*bar, 0);
    bar.add(first);
    assert_eq!(
        user_titles(&bar_ns),
        ["File", "Edit", "View"],
        "MenuBar reorder"
    );
    eprintln!("native_peer_runtime: PASS menu_order (Menu, MenuBar: insert(0) and reorder)");
}

/// `TabView::set_children` reorder: the native `NSTabView` order follows the list, every tab keeps
/// its content host, and the visible host and the native selection are the ones of
/// `selected_index` (PR #320 review fix, Issue #334). A realized TabView is released when its last
/// owner drops (the native delegate holds it weakly).
fn tab_view_reorder_keeps_hosts_and_selection() {
    let tab = |header: &str| {
        let item = TabViewItem::new();
        item.set_header(header);
        item.set_content(VerticalLayout::new() as Rc<dyn UIElementExt>);
        item
    };
    let (t1, t2, t3) = (tab("T1"), tab("T2"), tab("T3"));
    let tab_view = TabView::new();
    tab_view.set_children(vec![t1.clone(), t2.clone(), t3.clone()]);
    tab_view.set_selected_index(1);
    let peer = tab_view.__tab_view_peer();
    let snapshot = || {
        peer.as_any()
            .downcast_ref::<AppKitTabViewPeer>()
            .expect("AppKit TabView peer")
            .regression_snapshot()
    };
    let (before, before_selected) = snapshot();
    let titles = |s: &[(String, usize, bool)]| s.iter().map(|c| c.0.clone()).collect::<Vec<_>>();
    let host_of =
        |s: &[(String, usize, bool)], title: &str| s.iter().find(|c| c.0 == title).expect("chip").1;
    let visible = |s: &[(String, usize, bool)]| {
        s.iter()
            .filter(|c| c.2)
            .map(|c| c.0.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&before), ["T1", "T2", "T3"]);
    assert_eq!(visible(&before), ["T2"]);
    assert_eq!(before_selected, Some(1));

    tab_view.set_children(vec![t3.clone(), t1.clone(), t2.clone()]);
    let (after, after_selected) = snapshot();
    assert_eq!(
        titles(&after),
        ["T3", "T1", "T2"],
        "chip order follows the list"
    );
    for title in ["T1", "T2", "T3"] {
        assert_eq!(
            host_of(&before, title),
            host_of(&after, title),
            "{title} keeps its content host"
        );
    }
    let selected = tab_view.selected_index();
    let selected_header = [&t3, &t1, &t2][selected].header();
    assert_eq!(
        visible(&after),
        [selected_header],
        "the only visible host is the tab at selected_index"
    );
    assert_eq!(
        after_selected,
        Some(selected),
        "the native selection follows"
    );

    drop(peer);
    let weak = Rc::downgrade(&tab_view);
    drop(tab_view);
    assert!(weak.upgrade().is_none(), "a realized TabView is released");
    eprintln!(
        "native_peer_runtime: PASS tab_view_reorder (tabs {:?}, hosts kept, visible {:?}, released)",
        titles(&after),
        visible(&after)
    );
}

/// Dropdown: the native selection matches Core's `selected_index` after items are added and
/// removed, and a native pick reaches the two-way value once.
fn dropdown_selection_survives_item_changes() {
    let item = |text: &str| {
        let item = DropdownItem::new();
        item.set_text(text);
        item
    };
    let dropdown = Dropdown::new();
    dropdown.set_items(vec![item("S"), item("M"), item("L")]);
    dropdown.set_selected_index(1);
    let ns: Retained<NSPopUpButton> = native(&dropdown);
    // Core keeps the selected index across item changes; the rebuilt native list must show it.
    let check = |step: &str| {
        assert_eq!(
            ns.indexOfSelectedItem(),
            1,
            "native selection stays on Core's index 1 after {step}"
        );
    };
    check("initial");
    dropdown.add(item("XL"));
    check("add");
    ListExt::remove_at(&*dropdown, 3);
    check("remove");

    let picks = Rc::new(RefCell::new(Vec::new()));
    let picks_cb = Rc::clone(&picks);
    dropdown.set_on_selected_index_change(Box::new(move |i| picks_cb.borrow_mut().push(i)));
    ns.selectItemAtIndex(2);
    fire_target(&ns);
    assert_eq!(*picks.borrow(), [2], "a native pick reports once");
    dropdown.add(item("XL"));
    assert_eq!(
        ns.indexOfSelectedItem(),
        2,
        "the picked index survives a later add"
    );
    eprintln!("native_peer_runtime: PASS dropdown_selection (add/remove keep index, pick=2 once)");
}

/// Issue #330: the content of a native TabView's selected page and of a native ScrollView is
/// reachable from the owning host's accessibility tree at the owner's position; an unselected
/// page is not; switching tabs switches what is exposed; a nested root-level node's parent is in
/// the owning host's tree.
fn nested_hosted_trees_are_spliced_into_the_owner() {
    use crate::host::TreeHost;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize};

    fn children(object: &AnyObject) -> Vec<Retained<AnyObject>> {
        let children: Option<Retained<NSArray<AnyObject>>> =
            unsafe { msg_send![object, accessibilityChildren] };
        children.map(|c| c.to_vec()).unwrap_or_default()
    }
    fn label(object: &AnyObject) -> Option<String> {
        let label: Option<Retained<NSString>> = unsafe { msg_send![object, accessibilityLabel] };
        label.map(|l| l.to_string())
    }
    /// Labels in depth-first public order, each with its parent's label path checked.
    fn labels(object: &AnyObject, out: &mut Vec<(String, Retained<AnyObject>)>) {
        for child in children(object) {
            if let Some(text) = label(&child) {
                out.push((text, child.clone()));
            }
            labels(&child, out);
        }
    }
    let button = |text: &str| {
        let button = Button::new();
        button.set_text(text);
        button as Rc<dyn UIElementExt>
    };
    let page = |header: &str, content: &str| {
        let item = TabViewItem::new();
        item.set_header(header);
        let layout = VerticalLayout::new();
        layout.children().add(button(content));
        item.set_content(layout as Rc<dyn UIElementExt>);
        item
    };

    let mtm = crate::ffi::mtm();
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(480.0, 360.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let outer = TreeHost::new();
    window.setContentView(Some(&outer));

    let tab_view = TabView::new();
    tab_view.set_children(vec![page("A", "page-a-button"), page("B", "page-b-button")]);
    tab_view.set_selected_index(0);
    tab_view.set_height(160.0);
    let scroll = ScrollView::new();
    scroll.set_height(80.0);
    let scrolled = VerticalLayout::new();
    scrolled.children().add(button("scrolled-button"));
    // Content taller than the viewport, so hidden rows extend below the ScrollView.
    for row in 0..12 {
        scrolled
            .children()
            .add(button(&format!("hidden-row-{row}")));
    }
    scroll.set_content(scrolled as Rc<dyn UIElementExt>);
    let root = VerticalLayout::new();
    root.children().add(button("before"));
    root.children()
        .add(tab_view.clone() as Rc<dyn UIElementExt>);
    root.children().add(scroll.clone() as Rc<dyn UIElementExt>);
    root.children().add(button("after"));
    outer.set_tree(root as Rc<dyn UIElementExt>);
    let settle = || {
        outer.setNeedsLayout(true);
        outer.layoutSubtreeIfNeeded();
    };
    settle();

    let collect = || {
        let mut out = Vec::new();
        labels(&outer, &mut out);
        out
    };
    let names = |found: &[(String, Retained<AnyObject>)]| {
        found.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>()
    };
    let found = collect();
    let order = names(&found);
    let position = |name: &str| order.iter().position(|t| t == name);
    assert!(
        position("page-a-button").is_some(),
        "selected page is exposed: {order:?}"
    );
    assert!(
        position("page-b-button").is_none(),
        "unselected page is hidden: {order:?}"
    );
    assert!(
        position("scrolled-button").is_some(),
        "ScrollView content is exposed: {order:?}"
    );
    assert!(
        position("before") < position("page-a-button")
            && position("page-a-button") < position("scrolled-button")
            && position("scrolled-button") < position("after"),
        "nested content sits at its owner's position: {order:?}"
    );

    // A nested root-level node's parent is in the owning host's tree, never the nested host.
    let (_, page_a) = found
        .iter()
        .find(|(t, _)| t == "page-a-button")
        .expect("page a");
    let mut parent: Option<Retained<AnyObject>> =
        unsafe { msg_send![&**page_a, accessibilityParent] };
    let outer_ptr = Retained::as_ptr(&outer) as *const AnyObject;
    let mut reached_outer = false;
    for _ in 0..16 {
        let Some(current) = parent else { break };
        if Retained::as_ptr(&current) == outer_ptr {
            reached_outer = true;
            break;
        }
        assert!(
            children(&current)
                .iter()
                .any(|c| label(c).is_some() || !children(c).is_empty())
                || label(&current).is_some(),
            "every ancestor is a public element"
        );
        parent = unsafe { msg_send![&*current, accessibilityParent] };
    }
    assert!(
        reached_outer,
        "the parent chain of nested content reaches the owning host"
    );

    // Hit testing over `after` (below the ScrollView, where its scrolled-out rows would lie)
    // returns `after`, not a hidden nested row.
    let (_, after) = found.iter().find(|(t, _)| t == "after").expect("after");
    let frame: NSRect = unsafe { msg_send![&**after, accessibilityFrame] };
    let center = NSPoint::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let hit: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*outer, accessibilityHitTest: center] };
    let hit_label = hit.as_deref().and_then(label);
    assert_eq!(
        hit_label.as_deref(),
        Some("after"),
        "hit test over a sibling below the ScrollView"
    );
    let (_, scrolled_button) = found
        .iter()
        .find(|(t, _)| t == "scrolled-button")
        .expect("scrolled");
    let frame: NSRect = unsafe { msg_send![&**scrolled_button, accessibilityFrame] };
    let center = NSPoint::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let hit: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*outer, accessibilityHitTest: center] };
    assert_eq!(
        hit.as_deref().and_then(label).as_deref(),
        Some("scrolled-button"),
        "hit test over visible nested content"
    );

    tab_view.set_selected_index(1);
    settle();
    let order = names(&collect());
    assert!(
        order.iter().any(|t| t == "page-b-button") && !order.iter().any(|t| t == "page-a-button"),
        "switching tabs switches the exposed page: {order:?}"
    );

    window.close();
    eprintln!(
        "native_peer_runtime: PASS nested_hosted_trees (TabView page + ScrollView spliced in order, parent chain, tab switch)"
    );
}

/// Issue #449: a native TabView is a tab group whose tabs carry their title, selection and place
/// on screen, before the shown page. The places are where `NSTabView` itself finds the tabs, and
/// follow title, list and size changes. Pressing a tab selects it like a click.
fn tab_view_exposes_its_tabs() {
    use crate::host::TreeHost;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSBackingStoreType, NSTabView, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSSize};

    fn list(array: Option<Retained<NSArray<AnyObject>>>) -> Vec<Retained<AnyObject>> {
        array.map(|items| items.to_vec()).unwrap_or_default()
    }
    fn text(value: Option<Retained<NSString>>) -> String {
        value.map(|value| value.to_string()).unwrap_or_default()
    }
    fn tab_view_in(view: &NSView) -> Option<Retained<NSTabView>> {
        view.subviews().iter().find_map(|child| {
            child
                .clone()
                .downcast::<NSTabView>()
                .ok()
                .or_else(|| tab_view_in(&child))
        })
    }
    let same = |a: &AnyObject, b: &AnyObject| std::ptr::eq(a, b);
    let label = |object: &AnyObject| text(unsafe { msg_send![object, accessibilityLabel] });
    let role = |object: &AnyObject| text(unsafe { msg_send![object, accessibilityRole] });
    let frame = |object: &AnyObject| -> NSRect { unsafe { msg_send![object, accessibilityFrame] } };

    let mtm = crate::ffi::mtm();
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(150.0, 150.0), NSSize::new(480.0, 300.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    let tab = |header: &str| {
        let item = TabViewItem::new();
        item.set_header(header);
        let page = TextBlock::new();
        page.set_text(&format!("page {header}"));
        item.set_content(page as Rc<dyn UIElementExt>);
        item
    };
    let tab_view = TabView::new();
    let reported = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&reported);
    tab_view.set_on_select(Box::new(move |index| sink.borrow_mut().push(index)));
    tab_view.set_children(vec![tab("One"), tab("Second tab"), tab("Three")]);
    tab_view.set_height(200.0);
    let above = TextBlock::new();
    above.set_text("above");
    let root = VerticalLayout::new();
    root.children().add(above as Rc<dyn UIElementExt>);
    root.children()
        .add(tab_view.clone() as Rc<dyn UIElementExt>);
    host.set_tree(root as Rc<dyn UIElementExt>);
    let settle = || {
        for _ in 0..3 {
            host.setNeedsLayout(true);
            host.layoutSubtreeIfNeeded();
        }
    };
    settle();
    let native_view = tab_view_in(&native::<_, NSView>(&tab_view)).expect("NSTabView");

    let group = || {
        list(unsafe { msg_send![&*host, accessibilityChildren] })
            .into_iter()
            .find(|child| role(child) == "AXTabGroup")
            .expect("a tab group")
    };
    let tabs = || list(unsafe { msg_send![&*group(), accessibilityTabs] });
    // `(titles, shown title, shown page)`; checks that every tab lies where NSTabView has it.
    let state = |step: &str| {
        let children = list(unsafe { msg_send![&*group(), accessibilityChildren] });
        let tabs = tabs();
        assert!(
            children
                .iter()
                .zip(&tabs)
                .all(|(child, tab)| same(child, tab)),
            "{step}: tabs come first"
        );
        for tab in &tabs {
            assert_eq!(role(tab), "AXRadioButton", "{step}");
            let area = frame(tab);
            assert!(
                area.size.width > 20.0 && area.size.height > 10.0,
                "{step}: {area:?}"
            );
            let center = NSPoint::new(
                area.origin.x + area.size.width / 2.0,
                area.origin.y + area.size.height / 2.0,
            );
            let point =
                native_view.convertPoint_fromView(window.convertPointFromScreen(center), None);
            let hit = native_view
                .tabViewItemAtPoint(point)
                .map(|item| item.label().to_string());
            assert_eq!(hit, Some(label(tab)), "{step}: {area:?}");
        }
        let shown: Vec<String> = tabs
            .iter()
            .filter(|tab| {
                let value: Option<Retained<NSNumber>> =
                    unsafe { msg_send![&***tab, accessibilityValue] };
                value.is_some_and(|value| value.as_f64() == 1.0)
            })
            .map(|tab| label(tab))
            .collect();
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*group(), accessibilityValue] };
        assert_eq!(
            value.map(|tab| label(&tab)),
            shown.first().cloned(),
            "{step}"
        );
        (
            tabs.iter().map(|tab| label(tab)).collect::<Vec<_>>(),
            shown,
            children[tabs.len()..]
                .iter()
                .map(|page| label(page))
                .collect::<Vec<_>>(),
        )
    };
    let expected = |titles: &[&str], shown: &str| {
        (
            titles.iter().map(|title| title.to_string()).collect(),
            vec![shown.to_string()],
            vec![format!("page {shown}")],
        )
    };
    assert_eq!(
        state("first"),
        expected(&["One", "Second tab", "Three"], "One")
    );

    let second = tabs()[1].clone();
    for _ in 0..2 {
        let pressed: bool = unsafe { msg_send![&*second, accessibilityPerformPress] };
        assert!(pressed);
    }
    assert_eq!(*reported.borrow(), [1], "reported once");
    assert_eq!(
        state("pressed"),
        expected(&["One", "Second tab", "Three"], "Second tab")
    );
    assert_eq!(
        native_view
            .selectedTabViewItem()
            .map(|item| item.label().to_string()),
        Some("Second tab".to_string())
    );

    // Each change is visible at once, without another layout pass.
    let before = frame(&tabs()[0]).size.width;
    tab_view.children().to_vec()[0].set_header("A much longer title");
    assert_eq!(
        state("renamed"),
        expected(
            &["A much longer title", "Second tab", "Three"],
            "Second tab"
        )
    );
    assert!(frame(&tabs()[0]).size.width > before + 20.0);
    let first = tab_view.children().remove_at(0);
    assert_eq!(
        state("removed"),
        expected(&["Second tab", "Three"], "Second tab")
    );
    tab_view.children().add(first);
    assert_eq!(
        state("added"),
        expected(
            &["Second tab", "Three", "A much longer title"],
            "Second tab"
        )
    );
    assert!(same(&tabs()[0], &second), "a tab keeps its element");
    window.setContentSize(NSSize::new(420.0, 260.0));
    settle();
    assert_eq!(
        state("resized"),
        expected(
            &["Second tab", "Three", "A much longer title"],
            "Second tab"
        )
    );

    // Headers that do not fit are shortened by different amounts, which the hit test above does not
    // know. macOS reports at least 24pt for a very narrow one, around its center.
    let items = tab_view.children();
    for title in [
        "A title that is long enough to be cut off",
        "B",
        "Another long title",
    ] {
        items.add(tab(title) as Rc<dyn TabViewItemExt>);
    }
    let areas: Vec<NSRect> = tabs().iter().map(|tab| frame(tab)).collect();
    let bounds = frame(&group());
    let end = |area: &NSRect| area.origin.x + area.size.width;
    assert!(areas[0].origin.x >= bounds.origin.x - 1.0 && end(&areas[5]) <= end(&bounds) + 1.0);
    let center = |area: &NSRect| area.origin.x + area.size.width / 2.0;
    assert!(
        areas
            .windows(2)
            .all(|pair| center(&pair[0]) < center(&pair[1])),
        "{areas:?}"
    );
    assert!(areas[3].size.width > 2.0 * areas[4].size.width, "{areas:?}");
    for _ in 0..3 {
        items.remove_at(3);
    }

    // Focus on the TabView is on its group; the native elements stay out of the tree.
    let focused =
        |object: &AnyObject| -> bool { unsafe { msg_send![object, isAccessibilityFocused] } };
    assert!(!focused(&group()));
    unsafe {
        let _: () = msg_send![&*group(), setAccessibilityFocused: true];
    }
    assert!(focused(&group()));
    let natives = list(unsafe { msg_send![&*host, accessibilityChildren] });
    assert_eq!(
        natives
            .iter()
            .filter(|child| role(child) == "AXTabGroup")
            .count(),
        1
    );

    tab_view.children().clear();
    assert!(tabs().is_empty());
    window.close();
    eprintln!(
        "native_peer_runtime: PASS tab_view_accessibility (group, tabs in place after rename/remove/add/resize, press selects once)"
    );
}

/// Issue #329: an unmodified Return reaching a first-responder `TreeHost` (outer or nested) fires
/// the window's `is_default` button exactly once; a modified Return or another key does not, and a
/// window without a default button ignores Return.
fn default_button_answers_return_from_tree_host() {
    use crate::host::TreeHost;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{
        NSBackingStoreType, NSButton, NSEvent, NSEventModifierFlags, NSEventType, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let mtm = crate::ffi::mtm();
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(240.0, 120.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let outer = TreeHost::new();
    let nested = TreeHost::new();
    window.setContentView(Some(&outer));
    outer.addSubview(&nested);

    let key = |code: u16, chars: &str, flags: NSEventModifierFlags| -> Retained<NSEvent> {
        let chars = NSString::from_str(chars);
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::new(0.0, 0.0),
            flags,
            0.0,
            window.windowNumber(),
            None,
            &chars,
            &chars,
            false,
            code,
        )
        .expect("synthetic key event")
    };
    let press = |host: &TreeHost, event: &NSEvent| {
        assert!(
            window.makeFirstResponder(Some(host)),
            "host becomes first responder"
        );
        unsafe {
            let _: () = msg_send![host, keyDown: event];
        }
    };
    let none = NSEventModifierFlags::empty();

    // No default button yet: Return is a no-op.
    press(&outer, &key(36, "\r", none));

    let clicks = Rc::new(Cell::new(0_u32));
    let button = Button::new();
    button.set_text("OK");
    button.set_is_default(true);
    let clicks_cb = Rc::clone(&clicks);
    button.set_on_click(Box::new(move || clicks_cb.set(clicks_cb.get() + 1)));
    let ns: Retained<NSButton> = native(&button);
    outer.addSubview(&ns);

    press(&outer, &key(36, "\r", none));
    assert_eq!(
        clicks.get(),
        1,
        "Return on the outer host fires the default button once"
    );
    press(&nested, &key(36, "\r", none));
    assert_eq!(
        clicks.get(),
        2,
        "Return on a nested host fires the default button once"
    );
    press(&outer, &key(36, "\r", NSEventModifierFlags::Shift));
    press(&outer, &key(36, "\r", NSEventModifierFlags::Command));
    press(&outer, &key(0, "a", none));
    press(&outer, &key(53, "\u{1b}", none));
    assert_eq!(
        clicks.get(),
        2,
        "modified Return and other keys do not fire it"
    );

    button.set_is_default(false);
    press(&outer, &key(36, "\r", none));
    assert_eq!(
        clicks.get(),
        2,
        "a button that is no longer default ignores Return"
    );

    window.close();
    eprintln!(
        "native_peer_runtime: PASS default_button_return (outer=1, nested=1, filtered=4, unset=0)"
    );
}

/// Issue #334: the native `NSTabView` shows only Core's selection. Structural and programmatic
/// changes report nothing; a user selection shows its page and reports once; an empty or
/// out-of-range index leaves the native control with no selection and no visible page; the page
/// area always matches the native `contentRect`; `dispose` detaches the delegate.
fn native_tab_view_follows_core_selection_only() {
    use crate::host::TreeHost;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let mtm = crate::ffi::mtm();
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(480.0, 300.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    let tab = |header: &str| {
        let item = TabViewItem::new();
        item.set_header(header);
        item.set_content(VerticalLayout::new() as Rc<dyn UIElementExt>);
        item
    };
    let tab_view = TabView::new();
    let reported = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&reported);
    tab_view.set_on_select(Box::new(move |index| sink.borrow_mut().push(index)));
    host.set_tree(tab_view.clone() as Rc<dyn UIElementExt>);
    let settle = || {
        for _ in 0..3 {
            host.setNeedsLayout(true);
            host.layoutSubtreeIfNeeded();
        }
    };
    settle();
    let peer = tab_view.__tab_view_peer();
    let appkit = || {
        peer.as_any()
            .downcast_ref::<AppKitTabViewPeer>()
            .expect("AppKit TabView peer")
    };
    let visible = || {
        let (rows, selected) = appkit().regression_snapshot();
        let shown: Vec<String> = rows.iter().filter(|r| r.2).map(|r| r.0.clone()).collect();
        (shown, selected)
    };

    // Empty: nothing selected natively, nothing reported.
    assert_eq!(visible(), (Vec::<String>::new(), None));
    // Inserting tabs never lets NSTabView auto-select the first one behind Core's back.
    let list: &dyn ListExt<dyn TabViewItemExt> = &*tab_view;
    list.add(tab("A") as Rc<dyn TabViewItemExt>);
    list.add(tab("B") as Rc<dyn TabViewItemExt>);
    list.insert(0, tab("C") as Rc<dyn TabViewItemExt>);
    assert_eq!(tab_view.selected_index(), 0);
    assert_eq!(visible(), (vec!["C".to_string()], Some(0)));

    // A programmatic selection is shown, not reported.
    tab_view.set_selected_index(2);
    assert_eq!(visible(), (vec!["B".to_string()], Some(2)));
    // Out of range: kept by Core, no native selection, no page.
    tab_view.set_selected_index(7);
    assert_eq!(tab_view.selected_index(), 7);
    assert_eq!(visible(), (Vec::<String>::new(), None));
    tab_view.set_selected_index(1);
    assert!(
        reported.borrow().is_empty(),
        "programmatic selection is not reported"
    );

    // A user selection shows the page, then reports once.
    appkit().regression_user_select(2);
    assert_eq!(tab_view.selected_index(), 2);
    assert_eq!(visible(), (vec!["B".to_string()], Some(2)));
    assert_eq!(*reported.borrow(), [2]);

    // Removing the selected (last) tab selects the new last one and reports it once; NSTabView's
    // own replacement choice never reaches Core.
    list.remove_at(2);
    assert_eq!(tab_view.selected_index(), 1);
    assert_eq!(visible(), (vec!["A".to_string()], Some(1)));
    assert_eq!(*reported.borrow(), [2, 1]);
    // Removing an unselected tab keeps the selected tab by identity.
    list.remove_at(0);
    assert_eq!(visible(), (vec!["A".to_string()], Some(0)));
    assert_eq!(*reported.borrow(), [2, 1, 0]);

    // The page area is exactly the native content rect, also after a resize.
    let (container, content) = appkit().regression_content_frames();
    assert_eq!(container, content);
    assert!(content.size.width > 0.0 && content.size.height > 0.0);
    window.setContentSize(NSSize::new(320.0, 220.0));
    settle();
    let (container, resized) = appkit().regression_content_frames();
    assert_eq!(container, resized);
    assert!(resized.size.width < content.size.width);

    list.clear();
    assert_eq!(visible(), (Vec::<String>::new(), None));
    assert_eq!(
        *reported.borrow(),
        [2, 1, 0],
        "an emptied list reports nothing"
    );

    assert!(appkit().regression_has_delegate());
    peer.dispose();
    assert!(
        !appkit().regression_has_delegate(),
        "dispose detaches the delegate"
    );
    window.close();
    eprintln!(
        "native_peer_runtime: PASS native_tab_view_selection (no auto-select, out-of-range none, user select once, contentRect {:?})",
        resized.size
    );
}

/// Issue #334: a native control culled to `0 x 0` (an unselected `CustomTabView` page) is detached
/// in the same pass instead of staying on screen at its last frame, and after paint containers are
/// reordered every native island's backing layer is above every paint container again.
fn native_islands_follow_culling_and_paint_reorder() {
    use crate::host::TreeHost;
    use objc2::{DefinedClass, MainThreadOnly};
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let mtm = crate::ffi::mtm();
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 240.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    let settle = || {
        for _ in 0..3 {
            host.setNeedsLayout(true);
            host.layoutSubtreeIfNeeded();
            window.displayIfNeeded();
        }
    };
    let rect = |height: f32| {
        let r = Rectangle::new();
        r.set_height(height);
        r.set_fill(Some(elwindui_core::graphics::Color::rgb(200, 0, 0).into()));
        r
    };
    let text_box = TextBox::new();
    text_box.set_height(40.0);
    let first = rect(30.0);
    let root = VerticalLayout::new();
    root.children().add(first.clone() as Rc<dyn UIElementExt>);
    root.children()
        .add(text_box.clone() as Rc<dyn UIElementExt>);
    root.children().add(rect(30.0) as Rc<dyn UIElementExt>);
    host.set_tree(root.clone() as Rc<dyn UIElementExt>);
    settle();
    let islands = || host.ivars().native_containers.borrow().len();
    assert_eq!(islands(), 1, "the TextBox has an island");

    // Paint reorder: move the first rectangle to the end, then every island layer must be above
    // every paint container.
    root.children()
        .remove(&(first.clone() as Rc<dyn UIElementExt>));
    root.children().add(first.clone() as Rc<dyn UIElementExt>);
    settle();
    let layer = host.layer().expect("layer-backed host");
    let sublayers: Vec<Retained<objc2_quartz_core::CALayer>> = unsafe { layer.sublayers() }
        .map(|array| array.iter().collect())
        .unwrap_or_default();
    let index_of = |target: &objc2_quartz_core::CALayer| {
        sublayers
            .iter()
            .position(|candidate| std::ptr::eq(&**candidate, target))
    };
    let lowest_island = host
        .ivars()
        .native_containers
        .borrow()
        .values()
        .filter_map(|island| island.layer())
        .filter_map(|island_layer| index_of(&island_layer))
        .min()
        .expect("the island has a backing layer among the host sublayers");
    let highest_paint = host
        .ivars()
        .replay_state
        .borrow()
        .group_layers
        .values()
        .filter_map(|container| index_of(container))
        .max()
        .expect("paint containers are host sublayers");
    assert!(
        lowest_island > highest_paint,
        "island layer {lowest_island} must be above paint container {highest_paint}"
    );

    // Culling: arranged to 0 x 0, the control is still in the hosted tree, so its island is kept
    // and hidden in place in that same pass, and shown again in place (Issue #350 / PR #354).
    let island_hidden = || {
        host.ivars()
            .native_containers
            .borrow()
            .values()
            .all(|island| island.isHidden())
    };
    text_box.set_height(0.0);
    host.setNeedsLayout(true);
    host.layoutSubtreeIfNeeded();
    assert_eq!(islands(), 1, "a culled control keeps its island");
    assert!(
        island_hidden(),
        "a culled control's island is hidden in the same pass"
    );
    text_box.set_height(40.0);
    settle();
    assert_eq!(islands(), 1, "the same island is used when visible again");
    assert!(!island_hidden(), "it is shown again in place");
    window.close();
    eprintln!(
        "native_peer_runtime: PASS native_island_cull_and_order (island above paint {lowest_island}>{highest_paint}, culled island hidden in place)"
    );
}

/// Runs the event loop until everything queued on the main queue so far has run.
fn drain_main_queue() {
    use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
    use std::sync::atomic::{AtomicBool, Ordering};

    let reached = std::sync::Arc::new(AtomicBool::new(false));
    let marker = std::sync::Arc::clone(&reached);
    dispatch2::DispatchQueue::main().exec_async(move || marker.store(true, Ordering::Release));
    let started = std::time::Instant::now();
    loop {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.05, false);
        if reached.load(Ordering::Acquire) {
            return;
        }
        assert!(started.elapsed().as_secs() < 10, "the main queue is stuck");
    }
}

/// Issue #337: focus that passes through the window itself and straight back to the same native
/// field (AppKit's end-and-re-begin editing on Return) fires neither `on_lost_focus` nor
/// `on_got_focus`; focus that stays on the window fires `on_lost_focus` once; moving to another
/// native field still fires lost/gained synchronously.
fn focus_bounce_through_the_window_is_not_a_focus_change() {
    use crate::host::TreeHost;
    use objc2_app_kit::{NSTextField, NSView};

    let counted = |text_box: &Rc<TextBox>| {
        let (got, lost) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_u32)));
        let got_cb = Rc::clone(&got);
        text_box.register_routed_handler::<()>(
            "on_got_focus",
            Box::new(move |_, _| got_cb.set(got_cb.get() + 1)),
        );
        let lost_cb = Rc::clone(&lost);
        text_box.register_routed_handler::<()>(
            "on_lost_focus",
            Box::new(move |_, _| lost_cb.set(lost_cb.get() + 1)),
        );
        (got, lost)
    };

    let (first, second) = (TextBox::new(), TextBox::new());
    let (got, lost) = counted(&first);
    let (got_second, lost_second) = counted(&second);
    let root = VerticalLayout::new();
    root.children().add(first.clone() as Rc<dyn UIElementExt>);
    root.children().add(second.clone() as Rc<dyn UIElementExt>);
    let window = Window::new();
    window.set_content(root as Rc<dyn UIElementExt>);
    window.__window_peer();
    let first_field: Retained<NSTextField> = native(&first);
    let second_field: Retained<NSTextField> = native(&second);
    // The window's content host is the nearest `TreeHost` above the field.
    let host_of = |field: &NSTextField| -> Option<Retained<TreeHost>> {
        let mut view: Option<Retained<NSView>> = unsafe { field.superview() };
        while let Some(current) = view {
            match current.downcast::<TreeHost>() {
                Ok(host) => return Some(host),
                Err(current) => view = unsafe { current.superview() },
            }
        }
        None
    };
    for _ in 0..3 {
        if let Some(host) = host_of(&first_field) {
            host.setNeedsLayout(true);
            host.layoutSubtreeIfNeeded();
        }
    }
    let ns_window = first_field
        .window()
        .expect("the field is in the Window's view tree");
    let counts = || (got.get(), lost.get());

    assert!(ns_window.makeFirstResponder(Some(&first_field)));
    assert_eq!(counts(), (1, 0), "focusing the field fires got_focus once");

    // The Return bounce: window, then straight back to the same field within one turn.
    assert!(ns_window.makeFirstResponder(None));
    assert!(ns_window.makeFirstResponder(Some(&first_field)));
    drain_main_queue();
    assert_eq!(
        counts(),
        (1, 0),
        "a bounce through the window is not a focus change"
    );

    // Focus that stays on the window is a real focus-out, reported once.
    assert!(ns_window.makeFirstResponder(None));
    assert_eq!(counts(), (1, 0), "the focus-out to the window is deferred");
    drain_main_queue();
    assert_eq!(
        counts(),
        (1, 1),
        "focus that stays on the window fires lost_focus once"
    );

    // Field to field stays synchronous.
    assert!(ns_window.makeFirstResponder(Some(&first_field)));
    assert!(ns_window.makeFirstResponder(Some(&second_field)));
    assert_eq!(
        counts(),
        (2, 2),
        "moving to another field fires lost_focus synchronously"
    );
    assert_eq!((got_second.get(), lost_second.get()), (1, 0));
    drain_main_queue();
    assert_eq!(counts(), (2, 2), "no stray deferred lost_focus");
    assert_eq!((got_second.get(), lost_second.get()), (1, 0));

    window.close();
    eprintln!(
        "native_peer_runtime: PASS focus_bounce (bounce=0 events, window focus-out=1 deferred, field-to-field synchronous)"
    );
}

/// Issue #341: Core `focus()` on a native control makes its native view the window's first
/// responder with `FocusState::Programmatic` and one got/lost pair; focusing a self-drawn tab stop
/// takes first responder back to the host; a slider becomes first responder when AppKit allows it
/// (keyboard navigation on).
fn programmatic_focus_moves_the_native_first_responder() {
    use crate::host::TreeHost;
    use elwindui_core::input::FocusState;
    use objc2_app_kit::{NSResponder, NSSlider, NSTextField, NSView};

    let field = TextBox::new();
    let (got, lost) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_u32)));
    let got_cb = Rc::clone(&got);
    field.register_routed_handler::<()>(
        "on_got_focus",
        Box::new(move |_, _| got_cb.set(got_cb.get() + 1)),
    );
    let lost_cb = Rc::clone(&lost);
    field.register_routed_handler::<()>(
        "on_lost_focus",
        Box::new(move |_, _| lost_cb.set(lost_cb.get() + 1)),
    );
    let slider = Slider::new();
    slider.set_max(1.0);
    let reported: Rc<RefCell<Vec<f32>>> = Rc::new(RefCell::new(Vec::new()));
    let reported_cb = Rc::clone(&reported);
    slider.set_on_value_change(Box::new(move |value| reported_cb.borrow_mut().push(value)));
    let stepped = Slider::new();
    stepped.set_max(2.0);
    stepped.set_step(0.25);
    stepped.set_value(1.0);
    let stepped_reported: Rc<RefCell<Vec<f32>>> = Rc::new(RefCell::new(Vec::new()));
    let stepped_reported_cb = Rc::clone(&stepped_reported);
    stepped.set_on_value_change(Box::new(move |value| {
        stepped_reported_cb.borrow_mut().push(value)
    }));
    let default_clicks = Rc::new(Cell::new(0_u32));
    let default_button = Button::new();
    default_button.set_text("OK");
    default_button.set_is_default(true);
    let default_clicks_cb = Rc::clone(&default_clicks);
    default_button.set_on_click(Box::new(move || {
        default_clicks_cb.set(default_clicks_cb.get() + 1)
    }));
    let pad = VerticalLayout::new();
    pad.set_tab_stop(true);
    let root = VerticalLayout::new();
    root.children().add(field.clone() as Rc<dyn UIElementExt>);
    root.children().add(slider.clone() as Rc<dyn UIElementExt>);
    root.children().add(stepped.clone() as Rc<dyn UIElementExt>);
    root.children()
        .add(default_button.clone() as Rc<dyn UIElementExt>);
    root.children().add(pad.clone() as Rc<dyn UIElementExt>);
    let window = Window::new();
    window.set_content(root as Rc<dyn UIElementExt>);
    window.__window_peer();
    let field_ns: Retained<NSTextField> = native(&field);
    let slider_ns: Retained<NSSlider> = native(&slider);
    let host = {
        let mut view: Option<Retained<NSView>> = unsafe { field_ns.superview() };
        loop {
            let current = view.expect("the field sits under a TreeHost");
            match current.downcast::<TreeHost>() {
                Ok(host) => break host,
                Err(current) => view = unsafe { current.superview() },
            }
        }
    };
    for _ in 0..3 {
        host.setNeedsLayout(true);
        host.layoutSubtreeIfNeeded();
    }
    let ns_window = field_ns
        .window()
        .expect("the field is in the Window's view tree");
    // Whether `view` is the first responder or an ancestor of it (a text field's field editor).
    let first_responder_is_within = |view: &NSView| -> bool {
        let Some(responder) = ns_window.firstResponder() else {
            return false;
        };
        let mut current: Option<Retained<NSView>> = responder.downcast::<NSView>().ok();
        while let Some(candidate) = current {
            if std::ptr::eq::<NSView>(&*candidate, view) {
                return true;
            }
            current = unsafe { candidate.superview() };
        }
        false
    };
    let first_responder_is = |responder: &NSResponder| -> bool {
        ns_window
            .firstResponder()
            .is_some_and(|current| std::ptr::eq::<NSResponder>(&*current, responder))
    };

    assert!(field.focus(), "focus() on the TextBox succeeds");
    assert!(
        first_responder_is_within(&field_ns),
        "the TextBox's native field is first responder"
    );
    assert_eq!(field.focus_state(), FocusState::Programmatic);
    assert_eq!(
        (got.get(), lost.get()),
        (1, 0),
        "one got_focus, no lost_focus"
    );

    assert!(field.focus(), "refocusing the focused TextBox succeeds");
    assert_eq!((got.get(), lost.get()), (1, 0), "refocusing is idempotent");

    assert!(pad.focus(), "focus() on a self-drawn tab stop succeeds");
    assert!(
        first_responder_is(&host),
        "first responder goes back to the host for a self-drawn target"
    );
    assert_eq!(
        (got.get(), lost.get()),
        (1, 1),
        "the TextBox loses focus once"
    );

    assert!(slider.focus(), "focus() on the Slider moves Core focus");
    let slider_native = first_responder_is(&slider_ns);
    let mut arrow_step = None;
    if slider_ns.acceptsFirstResponder() {
        assert!(
            slider_native,
            "an NSSlider that accepts first responder becomes it"
        );
        // Real window delivery: the arrow bubbles from the NSSlider to the host, continues to the
        // window, and comes back as `moveRight:`; Return still fires the default button once.
        use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
        use objc2_foundation::NSPoint;
        let key = |code: u16, chars: &str, flags: NSEventModifierFlags| -> Retained<NSEvent> {
            let chars = NSString::from_str(chars);
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown,
                NSPoint::new(0.0, 0.0),
                flags,
                0.0,
                ns_window.windowNumber(),
                None,
                &chars,
                &chars,
                false,
                code,
            )
            .expect("synthetic key event")
        };
        let before = slider_ns.doubleValue();
        ns_window.sendEvent(&key(
            124,
            "\u{f703}",
            NSEventModifierFlags::NumericPad | NSEventModifierFlags::Function,
        ));
        let after = slider_ns.doubleValue();
        assert!(
            after > before,
            "right arrow moves the focused NSSlider: {before} -> {after}"
        );
        let last = reported.borrow().last().copied();
        assert!(
            last.is_some_and(|value| (value as f64 - after).abs() < 1e-6),
            "Core reports the native slider value once moved: {last:?} vs {after}"
        );
        arrow_step = Some(after - before);
        // A stepped slider moves exactly one step per arrow, in both directions.
        let stepped_ns: Retained<NSSlider> = native(&stepped);
        assert!(stepped.focus(), "focus() on the stepped Slider");
        let arrow = |code: u16, chars: &str| {
            ns_window.sendEvent(&key(
                code,
                chars,
                NSEventModifierFlags::NumericPad | NSEventModifierFlags::Function,
            ))
        };
        arrow(124, "\u{f703}");
        assert_eq!(
            stepped_ns.doubleValue(),
            1.25,
            "right arrow is one 0.25 step"
        );
        arrow(124, "\u{f703}");
        arrow(123, "\u{f702}");
        assert_eq!(
            stepped_ns.doubleValue(),
            1.25,
            "left arrow is one step back"
        );
        assert_eq!(
            *stepped_reported.borrow(),
            [1.25, 1.5, 1.25],
            "Core reports each step once, on the grid"
        );
        ns_window.sendEvent(&key(36, "\r", NSEventModifierFlags::empty()));
        assert_eq!(
            default_clicks.get(),
            1,
            "Return from a native first responder fires the default button once"
        );
    }
    window.close();
    eprintln!(
        "native_peer_runtime: PASS programmatic_focus (TextBox native+Programmatic, self-drawn -> host, slider native={slider_native}, accepts={}, arrow_step={arrow_step:?}, stepped=0.25/key, default_clicks={})",
        slider_ns.acceptsFirstResponder(),
        default_clicks.get()
    );
}

/// PR #343 review: an arrow on a native control inside a nested host (ScrollView content) reaches
/// the control, and the outer host's Core focus never sees it.
fn nested_native_arrow_does_not_reach_the_outer_host() {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSSlider};
    use objc2_foundation::NSPoint;

    let outer_keys = Rc::new(Cell::new(0_u32));
    let outer = VerticalLayout::new();
    outer.set_tab_stop(true);
    let outer_keys_cb = Rc::clone(&outer_keys);
    outer.register_routed_handler::<elwindui_core::input::KeyEventArgs>(
        "on_key_down",
        Box::new(move |_, _| outer_keys_cb.set(outer_keys_cb.get() + 1)),
    );
    let slider = Slider::new();
    slider.set_max(1.0);
    let scrolled = VerticalLayout::new();
    scrolled
        .children()
        .add(slider.clone() as Rc<dyn UIElementExt>);
    let scroll = ScrollView::new();
    scroll.set_height(80.0);
    scroll.set_content(scrolled as Rc<dyn UIElementExt>);
    let root = VerticalLayout::new();
    root.children().add(outer.clone() as Rc<dyn UIElementExt>);
    root.children().add(scroll.clone() as Rc<dyn UIElementExt>);
    let window = Window::new();
    window.set_content(root as Rc<dyn UIElementExt>);
    window.__window_peer();
    let scroll_ns: Retained<objc2_app_kit::NSScrollView> = native(&scroll);
    let Some(ns_window) = scroll_ns.window() else {
        panic!("the ScrollView is in the Window's view tree");
    };
    for _ in 0..3 {
        if let Some(content) = ns_window.contentView() {
            content.setNeedsLayout(true);
            content.layoutSubtreeIfNeeded();
        }
        if let Some(document) = scroll_ns.documentView() {
            document.setNeedsLayout(true);
            document.layoutSubtreeIfNeeded();
        }
    }
    let slider_ns: Retained<NSSlider> = native(&slider);
    if !slider_ns.acceptsFirstResponder() {
        window.close();
        eprintln!("native_peer_runtime: SKIP nested_native_arrow (keyboard navigation off)");
        return;
    }
    assert!(outer.focus(), "the outer host focuses its own tab stop");
    assert!(slider.focus(), "the nested host focuses its slider");
    assert!(ns_window.firstResponder().is_some_and(|r| std::ptr::eq(
        Retained::as_ptr(&r).cast::<()>(),
        Retained::as_ptr(&slider_ns).cast::<()>()
    )));
    let chars = NSString::from_str("\u{f703}");
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::NumericPad | NSEventModifierFlags::Function,
        0.0,
        ns_window.windowNumber(),
        None,
        &chars,
        &chars,
        false,
        124,
    )
    .expect("synthetic key event");
    let before = slider_ns.doubleValue();
    ns_window.sendEvent(&event);
    assert!(slider_ns.doubleValue() > before, "the nested slider moves");
    assert_eq!(
        outer_keys.get(),
        0,
        "the outer host's focused element sees no key"
    );
    window.close();
    eprintln!("native_peer_runtime: PASS nested_native_arrow (slider moved, outer on_key_down=0)");
}

/// Issue #306: `MenuItem.shortcut` reaches the native `NSMenuItem` as a lowercase key plus a
/// modifier mask; an unsupported string clears both, and `""` unregisters.
fn menu_item_shortcut_follows_the_grammar() {
    use objc2_app_kit::NSEventModifierFlags as M;

    let item = MenuItem::new();
    item.set_text("Save");
    let menu = Menu::new();
    menu.add(item.clone());
    let ns = __menu_peer_of(&*menu)
        .as_any()
        .downcast_ref::<crate::native_ui::menu::AppKitMenuPeer>()
        .expect("AppKit menu peer")
        .ns();
    let native = || {
        let entry = ns.itemAtIndex(0).expect("native entry");
        (
            entry.keyEquivalent().to_string(),
            entry.keyEquivalentModifierMask(),
        )
    };
    for (shortcut, expected) in [
        ("s", ("s", M::Command)),
        ("Cmd+Shift+S", ("s", M::Command | M::Shift)),
        ("Alt+1", ("1", M::Option)),
        ("Ctrl+X", ("x", M::Command)),
    ] {
        item.set_shortcut(shortcut);
        assert_eq!(
            native(),
            (expected.0.to_string(), expected.1),
            "{shortcut:?}"
        );
    }
    item.set_shortcut("Cmd+Shift+S");
    item.set_shortcut("F5");
    assert_eq!(native().0, "", "an unsupported shortcut registers nothing");
    item.set_shortcut("Cmd+Shift+S");
    item.set_shortcut("");
    assert_eq!(native().0, "", "an empty shortcut unregisters");
    eprintln!(
        "native_peer_runtime: PASS menu_shortcut (s, Cmd+Shift+S, Alt+1, Ctrl+X mapped; F5 and \"\" register nothing)"
    );
}

/// Issue #361: a native input that is first responder can be removed from the tree (relayout) or
/// have its host deactivated without the AppKit host re-entering `native_containers` while it is
/// mutably borrowed; focus leaves the removed field and Core no longer points at it.
fn removing_a_focused_native_field_does_not_panic() {
    use crate::host::TreeHost;
    use elwindui_core::input::FocusState;
    use objc2_app_kit::{NSResponder, NSTextField, NSView};

    fn host_of(view: &NSView) -> Retained<TreeHost> {
        let mut current: Option<Retained<NSView>> = unsafe { view.superview() };
        loop {
            let view = current.expect("the field sits under a TreeHost");
            match view.downcast::<TreeHost>() {
                Ok(host) => break host,
                Err(view) => current = unsafe { view.superview() },
            }
        }
    }
    fn relayout(host: &TreeHost) {
        for _ in 0..3 {
            host.setNeedsLayout(true);
            host.layoutSubtreeIfNeeded();
        }
    }
    fn counted(text_box: &Rc<TextBox>) -> Rc<Cell<u32>> {
        let lost = Rc::new(Cell::new(0_u32));
        let lost_cb = Rc::clone(&lost);
        text_box.register_routed_handler::<()>(
            "on_lost_focus",
            Box::new(move |_, _| lost_cb.set(lost_cb.get() + 1)),
        );
        lost
    }

    let field = TextBox::new();
    let keep = TextBox::new();
    let field_lost = counted(&field);
    let keep_lost = counted(&keep);
    let root = VerticalLayout::new();
    root.children().add(field.clone() as Rc<dyn UIElementExt>);
    root.children().add(keep.clone() as Rc<dyn UIElementExt>);
    let window = Window::new();
    window.set_content(root.clone() as Rc<dyn UIElementExt>);
    window.__window_peer();
    let field_ns: Retained<NSTextField> = native(&field);
    let keep_ns: Retained<NSTextField> = native(&keep);
    let ns_window = field_ns
        .window()
        .expect("the field is in the Window's view tree");
    let host = host_of(&field_ns);
    relayout(&host);
    // Whether `view` is the first responder or an ancestor of it (a text field's field editor).
    let within = |view: &NSView| -> bool {
        let Some(responder) = ns_window.firstResponder() else {
            return false;
        };
        let mut current: Option<Retained<NSView>> = responder.downcast::<NSView>().ok();
        while let Some(candidate) = current {
            if std::ptr::eq::<NSView>(&*candidate, view) {
                return true;
            }
            current = unsafe { candidate.superview() };
        }
        false
    };
    let host_is_first_responder = || {
        let host_responder: &NSResponder = &host;
        ns_window
            .firstResponder()
            .is_some_and(|current| std::ptr::eq::<NSResponder>(&*current, host_responder))
    };

    // (a) Removing the focused field from its parent, then relaying out.
    assert!(field.focus(), "focus() on the TextBox succeeds");
    assert!(
        within(&field_ns),
        "the field is first responder before removal"
    );
    let field_node: Rc<dyn UIElementExt> = field.clone();
    assert!(root.children().remove(&field_node), "the field is removed");
    relayout(&host);
    drain_main_queue();
    assert!(
        host_is_first_responder(),
        "first responder moved from the removed field to the host"
    );
    assert!(
        field_ns.window().is_none(),
        "the removed field's island is detached from the window"
    );
    assert!(host.focused_element().is_none(), "Core focus was released");
    assert_eq!(
        field_lost.get(),
        1,
        "the removed field lost focus exactly once"
    );
    assert!(keep.focus(), "the remaining field still takes focus");
    assert!(
        within(&keep_ns),
        "the remaining field becomes first responder"
    );
    assert_eq!(keep.focus_state(), FocusState::Programmatic);

    // (b) Deactivating a host whose native field is first responder.
    host.set_active(false);
    drain_main_queue();
    assert!(
        !within(&keep_ns),
        "first responder left the deactivated host's field"
    );
    assert!(
        host_is_first_responder()
            || ns_window
                .firstResponder()
                .is_none_or(|r| r.downcast::<NSView>().is_err()),
        "first responder is the host or the window"
    );
    assert!(
        keep_ns.window().is_none(),
        "the deactivated host released its island"
    );
    assert!(
        host.focused_element().is_none(),
        "an inactive host keeps no Core focus"
    );
    assert_eq!(
        keep_lost.get(),
        1,
        "the field lost focus exactly once on deactivation"
    );
    host.set_active(true);
    relayout(&host);
    assert!(
        keep.focus(),
        "the field takes focus again after reactivation"
    );
    assert!(within(&keep_ns), "and becomes first responder again");

    // (c) The deferred path: the field resigns to the window (reported on a later main-queue
    // turn, `DeferredFocusLost`), and the host is deactivated before that report runs. The
    // deactivation releases Core focus itself, and the later report does not notify again.
    let lost_before = keep_lost.get();
    let _ = ns_window.makeFirstResponder(None);
    assert!(
        host.focused_element().is_some(),
        "a resign to the window is not reported synchronously"
    );
    host.set_active(false);
    assert!(
        host.focused_element().is_none(),
        "deactivation releases Core focus even while the native loss is deferred"
    );
    assert_eq!(
        keep_lost.get(),
        lost_before + 1,
        "lost focus once on deactivation"
    );
    drain_main_queue();
    assert_eq!(
        keep_lost.get(),
        lost_before + 1,
        "the deferred native loss does not notify a second time"
    );
    host.set_active(true);
    relayout(&host);
    assert!(
        keep.focus(),
        "the field takes focus after the deferred path as well"
    );
    window.close();
    eprintln!(
        "native_peer_runtime: PASS removing_a_focused_native_field_does_not_panic (remove, deactivate, deferred loss)"
    );
}

pub(crate) fn run_all() {
    input_controls_release_themselves_mid_callback();
    menu_order_follows_core_list();
    menu_item_shortcut_follows_the_grammar();
    tab_view_reorder_keeps_hosts_and_selection();
    dropdown_selection_survives_item_changes();
    programmatic_focus_moves_the_native_first_responder();
    removing_a_focused_native_field_does_not_panic();
    nested_native_arrow_does_not_reach_the_outer_host();
    focus_bounce_through_the_window_is_not_a_focus_change();
    native_tab_view_follows_core_selection_only();
    native_islands_follow_culling_and_paint_reorder();
    nested_hosted_trees_are_spliced_into_the_owner();
    tab_view_exposes_its_tabs();
    default_button_answers_return_from_tree_host();
    appearance_change_during_relayout_keeps_a_follow_up_pass();
    set_tree_after_an_appearance_request_measures_the_new_root();
    ax_focus_reports_the_synthetic_owner();
    keyboard_traversal_moves_the_first_responder();
    tab_from_a_native_text_control_moves_core_focus();
    tab_crosses_nested_hosts();
    hiding_the_focused_page_moves_focus_to_the_tab_view();
    tab_onto_a_refusing_control_keeps_keys_in_its_host();
    focus_moved_by_a_lost_handler_wins_natively();
    selection_made_by_a_lost_handler_wins();
    focus_taken_back_by_the_losing_field_stays_there();
    collapsing_a_scroll_view_releases_focus_in_it();
    press_on_blank_space_keeps_keys_with_nested_focus();
    replaced_and_removed_content_leaves_the_tab_order();
    native_controls_settle_on_their_final_size();
    tab_pages_keep_settled_native_sizes();
    hidden_native_controls_follow_a_backing_scale_change();
    idle_relayout_measures_only_the_invalidated_path();
    one_update_checks_its_corrected_native_sizes();
    collapsed_page_hides_its_native_editor_in_place();
    refused_focus_keeps_the_native_focus();
    scroll_view_root_margin_included_in_content_host_frame_and_hit_test();
}

/// The sRGB foreground of every unset-or-set `CATextLayer` this host's replay produced.
fn host_text_colors(host: &crate::host::TreeHost) -> Vec<elwindui_core::graphics::Color> {
    use objc2::DefinedClass;
    use objc2_app_kit::{NSColor, NSColorSpace, NSForegroundColorAttributeName};
    use objc2_foundation::NSAttributedString;
    use objc2_quartz_core::CATextLayer;
    let state = host.ivars().replay_state.borrow();
    let mut colors = Vec::new();
    for container in state.group_layers.values() {
        for layer in unsafe { container.sublayers() }.unwrap_or_default().iter() {
            let Some(text_layer) = layer.downcast_ref::<CATextLayer>() else {
                continue;
            };
            let string = text_layer.string().expect("text layer string");
            let attributed = string
                .downcast_ref::<NSAttributedString>()
                .expect("attributed string");
            let value = unsafe {
                attributed.attribute_atIndex_effectiveRange(
                    NSForegroundColorAttributeName,
                    0,
                    std::ptr::null_mut(),
                )
            }
            .expect("foreground attribute");
            let srgb = value
                .downcast_ref::<NSColor>()
                .expect("NSColor")
                .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                .expect("sRGB");
            let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            colors.push(elwindui_core::graphics::Color::rgba(
                channel(srgb.redComponent() as f64),
                channel(srgb.greenComponent() as f64),
                channel(srgb.blueComponent() as f64),
                channel(srgb.alphaComponent() as f64),
            ));
        }
    }
    colors
}

fn is_light(color: elwindui_core::graphics::Color) -> bool {
    u16::from(color.r) + u16::from(color.g) + u16::from(color.b) > 384
}

/// A window with one `TreeHost` showing an unthemed `TextBlock`, for the Issue #384 checks.
fn appearance_host(
    text: &str,
) -> (
    Retained<objc2_app_kit::NSWindow>,
    Retained<crate::host::TreeHost>,
) {
    use crate::host::TreeHost;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    let mtm = crate::ffi::mtm();
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 120.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    let block = TextBlock::new();
    block.set_text(text);
    host.set_tree(block as Rc<dyn UIElementExt>);
    host.setNeedsLayout(true);
    host.layoutSubtreeIfNeeded();
    (window, host)
}

fn set_host_appearance(host: &crate::host::TreeHost, dark: bool) {
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSView,
    };
    let name = if dark {
        unsafe { NSAppearanceNameDarkAqua }
    } else {
        unsafe { NSAppearanceNameAqua }
    };
    let view: &NSView = host;
    view.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
}

/// Issue #384 (PR #385 review): an effective-appearance change that arrives while `relayout()` is
/// running (after the old label color was resolved) must still produce a follow-up pass, even when
/// the `setNeedsLayout(true)` made mid-pass is dropped by AppKit, and must not weaken a stronger
/// pending kind.
fn appearance_change_during_relayout_keeps_a_follow_up_pass() {
    use elwindui_core::ui::InvalidationKind;
    use objc2::DefinedClass;
    let (window, host) = appearance_host("reentrant");
    set_host_appearance(&host, false);
    host.setNeedsLayout(true);
    host.layoutSubtreeIfNeeded();
    let before = host_text_colors(&host);
    assert!(
        !before.is_empty() && before.iter().all(|c| !is_light(*c)),
        "Aqua host draws dark text: {before:?}"
    );

    // A stronger pending kind survives the appearance request.
    host.ivars().relaying_out.set(true);
    host.ivars()
        .pending_invalidation
        .set(Some(InvalidationKind::Measure));
    host.request_appearance_repaint();
    assert_eq!(
        host.ivars().pending_invalidation.get(),
        Some(InvalidationKind::Measure)
    );
    host.ivars().pending_invalidation.set(None);
    host.ivars().needs_another_pass.set(false);

    // Mid-pass notification: the appearance changes while `relaying_out` is set.
    set_host_appearance(&host, true);
    host.request_appearance_repaint();
    host.ivars().relaying_out.set(false);
    // AppKit may drop the mid-pass request when its layout pass ends.
    host.setNeedsLayout(false);
    assert_eq!(
        host.ivars().pending_invalidation.get(),
        Some(InvalidationKind::Render)
    );
    assert!(
        host.ivars().needs_another_pass.get(),
        "a mid-pass appearance request is deferred like a reentrant request_relayout"
    );
    host.finish_relayout();
    assert!(
        host.needsLayout(),
        "the deferred follow-up pass is scheduled after relayout"
    );
    host.layoutSubtreeIfNeeded();
    let after = host_text_colors(&host);
    assert!(
        !after.is_empty() && after.iter().all(|c| is_light(*c)),
        "DarkAqua host draws light text without another trigger: {after:?}"
    );
    window.close();
    eprintln!(
        "native_peer_runtime: PASS appearance_change_during_relayout (Measure kept, follow-up pass, {before:?} -> {after:?})"
    );
}

/// Issue #384 (PR #385 review): a pending paint-only appearance request must not let `set_tree`
/// skip the new root's first `Measure` on a same-size host; the next stable pass is a cache hit.
fn set_tree_after_an_appearance_request_measures_the_new_root() {
    let (window, host) = appearance_host("old");
    set_host_appearance(&host, true);
    host.setNeedsLayout(true);
    host.layoutSubtreeIfNeeded();
    host.request_appearance_repaint();

    let fresh = TextBlock::new();
    fresh.set_text("fresh content");
    host.set_tree(fresh.clone() as Rc<dyn UIElementExt>);
    let width = fresh.as_ui_element().arranged_width();
    assert!(
        width.is_some_and(|w| w > 0.0),
        "the new root is arranged when set_tree returns: {width:?}"
    );
    let colors = host_text_colors(&host);
    assert!(
        !colors.is_empty() && colors.iter().all(|c| is_light(*c)),
        "the new root's text uses the host's DarkAqua label color: {colors:?}"
    );

    let rebuilt_before = crate::render::stats::snapshot().groups_rebuilt;
    host.setNeedsLayout(true);
    host.layoutSubtreeIfNeeded();
    assert_eq!(
        crate::render::stats::snapshot().groups_rebuilt,
        rebuilt_before,
        "a stable pass after set_tree is a cache hit"
    );
    window.close();
    eprintln!(
        "native_peer_runtime: PASS set_tree_after_appearance_request (arranged width {width:?}, cache hit)"
    );
}

/// Issue #387: AX focus on a native control reports the owner's synthetic element (Core
/// identifier), never the hidden native view, for both the window and `NSApp`.
fn ax_focus_reports_the_synthetic_owner() {
    use crate::host::TreeHost;
    use objc2_app_kit::{NSApplication, NSTextField, NSView};

    let pad = VerticalLayout::new();
    pad.set_tab_stop(true);
    let field = TextBox::new();
    let root = VerticalLayout::new();
    root.children().add(pad.clone() as Rc<dyn UIElementExt>);
    root.children().add(field.clone() as Rc<dyn UIElementExt>);
    let window = Window::new();
    window.set_content(root as Rc<dyn UIElementExt>);
    window.__window_peer();
    let field_ns: Retained<NSTextField> = native(&field);
    let host = {
        let mut view: Option<Retained<NSView>> = unsafe { field_ns.superview() };
        loop {
            let current = view.expect("the field sits under a TreeHost");
            match current.downcast::<TreeHost>() {
                Ok(host) => break host,
                Err(current) => view = unsafe { current.superview() },
            }
        }
    };
    for _ in 0..3 {
        host.setNeedsLayout(true);
        host.layoutSubtreeIfNeeded();
    }
    let ns_window = field_ns
        .window()
        .expect("the field is in the Window's view tree");
    ns_window.makeKeyAndOrderFront(None);
    let app = NSApplication::sharedApplication(objc2::MainThreadMarker::new().expect("main"));
    let focused = |from_app: bool| -> Option<Retained<AnyObject>> {
        if from_app {
            unsafe { msg_send![&*app, accessibilityFocusedUIElement] }
        } else {
            unsafe { msg_send![&*ns_window, accessibilityFocusedUIElement] }
        }
    };
    let is_native_view = |object: &AnyObject| -> bool {
        object
            .downcast_ref::<NSView>()
            .is_some_and(|view| view.isDescendantOf(&field_ns))
            || object.class().name().to_string_lossy().contains("Cell")
    };

    assert!(field.focus(), "focus() on the TextBox");
    // Re-run the semantic projection so the snapshot reflects Core focus.
    host.setNeedsLayout(true);
    host.layoutSubtreeIfNeeded();
    let expected = field.accessibility_id().raw().to_string();
    let mut identifiers = Vec::new();
    for from_app in [false, true] {
        let object = focused(from_app).expect("an AX focused element");
        assert!(
            !is_native_view(&object),
            "AX focus (app={from_app}) is not the hidden native view: {:?}",
            object.class().name()
        );
        let identifier: Retained<NSString> =
            unsafe { msg_send![&*object, accessibilityIdentifier] };
        let ax_focused: bool = unsafe { msg_send![&*object, isAccessibilityFocused] };
        assert_eq!(
            identifier.to_string(),
            expected,
            "AX focus (app={from_app}) carries the TextBox's Core identifier"
        );
        assert!(
            ax_focused,
            "the reported element is AX-focused (app={from_app})"
        );
        identifiers.push(identifier.to_string());
    }

    assert!(pad.focus(), "focus() on the self-drawn tab stop");
    let object = focused(false).expect("an AX focused element");
    assert!(
        !is_native_view(&object),
        "with the host first responder, AX focus is not a native view"
    );
    window.close();
    eprintln!(
        "native_peer_runtime: PASS ax_focus_synthetic_owner (window and app report {identifiers:?}, self-drawn -> not native)"
    );
}

/// Issue #383: Tab and Shift+Tab traversal handled by the host moves AppKit's first responder
/// with Core focus, so a native TextBox reached by the keyboard receives the keys typed next.
fn keyboard_traversal_moves_the_first_responder() {
    use crate::host::TreeHost;
    use elwindui_core::input::FocusState;
    use objc2_app_kit::{
        NSEvent, NSEventModifierFlags, NSEventType, NSResponder, NSTextField, NSView,
    };
    use objc2_foundation::NSPoint;

    for shift in [false, true] {
        let pad = VerticalLayout::new();
        pad.set_tab_stop(true);
        let field = TextBox::new();
        let (got, lost) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_u32)));
        let got_cb = Rc::clone(&got);
        field.register_routed_handler::<()>(
            "on_got_focus",
            Box::new(move |_, _| got_cb.set(got_cb.get() + 1)),
        );
        let lost_cb = Rc::clone(&lost);
        field.register_routed_handler::<()>(
            "on_lost_focus",
            Box::new(move |_, _| lost_cb.set(lost_cb.get() + 1)),
        );
        let root = VerticalLayout::new();
        root.children().add(pad.clone() as Rc<dyn UIElementExt>);
        root.children().add(field.clone() as Rc<dyn UIElementExt>);
        let window = Window::new();
        window.set_content(root as Rc<dyn UIElementExt>);
        window.__window_peer();
        let field_ns: Retained<NSTextField> = native(&field);
        let host = {
            let mut view: Option<Retained<NSView>> = unsafe { field_ns.superview() };
            loop {
                let current = view.expect("the field sits under a TreeHost");
                match current.downcast::<TreeHost>() {
                    Ok(host) => break host,
                    Err(current) => view = unsafe { current.superview() },
                }
            }
        };
        for _ in 0..3 {
            host.setNeedsLayout(true);
            host.layoutSubtreeIfNeeded();
        }
        let ns_window = field_ns
            .window()
            .expect("the field is in the Window's view tree");
        ns_window.makeKeyAndOrderFront(None);
        let send = |code: u16, chars: &str, flags: NSEventModifierFlags| {
            let chars = NSString::from_str(chars);
            ns_window.sendEvent(
                &NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    NSEventType::KeyDown,
                    NSPoint::new(0.0, 0.0),
                    flags,
                    0.0,
                    ns_window.windowNumber(),
                    None,
                    &chars,
                    &chars,
                    false,
                    code,
                )
                .expect("synthetic key event"),
            );
        };
        let tab = |shift: bool| {
            if shift {
                send(48, "\u{19}", NSEventModifierFlags::Shift);
            } else {
                send(48, "\t", NSEventModifierFlags::empty());
            }
        };
        let first_responder_is_within = |view: &NSView| -> bool {
            let mut current: Option<Retained<NSView>> = ns_window
                .firstResponder()
                .and_then(|responder| responder.downcast::<NSView>().ok());
            while let Some(candidate) = current {
                if std::ptr::eq::<NSView>(&*candidate, view) {
                    return true;
                }
                current = unsafe { candidate.superview() };
            }
            false
        };

        assert!(pad.focus(), "focus() on the self-drawn tab stop");
        tab(shift);
        assert_eq!(
            field.focus_state(),
            FocusState::Keyboard,
            "Tab (shift={shift}) focuses the TextBox by keyboard"
        );
        assert!(
            first_responder_is_within(&field_ns),
            "Tab (shift={shift}) makes the TextBox's native field first responder"
        );
        assert_eq!(
            (got.get(), lost.get()),
            (1, 0),
            "one got_focus, no lost_focus"
        );
        send(7, "x", NSEventModifierFlags::empty());
        assert_eq!(
            field_ns.stringValue().to_string(),
            "x",
            "the key typed after Tab (shift={shift}) reaches the field"
        );

        // Back onto the self-drawn stop: Core moves first, then the host takes first responder.
        // Tab out of the field is covered by `tab_from_a_native_text_control_moves_core_focus`
        // (#381); this goes through Core focus directly.
        let previous = host.focused_element();
        assert!(pad.focus(), "focus() back on the self-drawn tab stop");
        assert!(previous.is_some());
        assert!(
            ns_window
                .firstResponder()
                .is_some_and(|r| std::ptr::eq::<NSResponder>(&*r, &***host)),
            "a self-drawn target takes first responder back to the host"
        );
        assert_eq!(
            (got.get(), lost.get()),
            (1, 1),
            "the TextBox loses focus once"
        );
        window.close();
    }
    eprintln!(
        "native_peer_runtime: PASS keyboard_traversal_first_responder (Tab and Shift+Tab: Keyboard, field first responder, typed text, events (1,0)->(1,1))"
    );
}

/// #316 G-2 (Issue #350 / PR #354): a native editor under a page wrapper that becomes `Collapsed`
/// (how `CustomTabView` hides a non-selected page) is hidden in place, not recreated. Its island
/// is `setHidden` with the editor still mounted in it; when the editor loses focus the host is
/// already first responder and the island still shown; text, caret and scroll position survive;
/// reselecting shows the same views at the same frame; and removing the page from the tree
/// (closing the document), hidden or shown, detaches the island.
fn collapsed_page_hides_its_native_editor_in_place() {
    use crate::host::TreeHost;
    use elwindui_core::layout::Visibility;
    use objc2::DefinedClass;
    use objc2_app_kit::{NSResponder, NSView};
    use objc2_foundation::{NSPoint, NSRange};

    let page = |area: &Rc<TextArea>| {
        let wrapper = VerticalLayout::new();
        area.set_height(120.0);
        wrapper.children().add(area.clone() as Rc<dyn UIElementExt>);
        wrapper
    };
    let (area1, area2) = (TextArea::new(), TextArea::new());
    let text: String = (1..=60).map(|line| format!("line {line}\n")).collect();
    area1.set_text(&text);
    area2.set_text("second document");
    let (page1, page2) = (page(&area1), page(&area2));
    page2.set_visibility(Visibility::Collapsed);
    let root = VerticalLayout::new();
    root.children().add(page1.clone() as Rc<dyn UIElementExt>);
    root.children().add(page2.clone() as Rc<dyn UIElementExt>);
    let window = Window::new();
    window.set_content(root.clone() as Rc<dyn UIElementExt>);
    window.__window_peer();

    let scroll: Retained<NSScrollView> = native(&area1);
    let text_view: Retained<NSTextView> =
        unsafe { Retained::cast_unchecked(scroll.documentView().expect("TextArea document view")) };
    let host = {
        let mut view: Option<Retained<NSView>> = unsafe { scroll.superview() };
        loop {
            let current = view.expect("the editor sits under a TreeHost");
            match current.downcast::<TreeHost>() {
                Ok(host) => break host,
                Err(current) => view = unsafe { current.superview() },
            }
        }
    };
    let settle = || {
        for _ in 0..3 {
            host.setNeedsLayout(true);
            host.layoutSubtreeIfNeeded();
        }
    };
    settle();
    let ns_window = scroll
        .window()
        .expect("the editor is in the Window's view tree");
    ns_window.makeKeyAndOrderFront(None);
    // An editor's island: its ancestor that is a direct subview of the host.
    let island_of = |scroll: &NSScrollView| -> Retained<NSView> {
        let mut current: Retained<NSView> = Retained::into_super(scroll.retain());
        loop {
            let parent = unsafe { current.superview() }.expect("the island is under the host");
            if std::ptr::eq::<NSView>(&*parent, &**host) {
                break current;
            }
            current = parent;
        }
    };
    let island = island_of(&scroll);
    let islands = || host.ivars().native_containers.borrow().len();
    let registered = |island: &NSView| {
        host.ivars()
            .native_containers
            .borrow()
            .values()
            .any(|c| std::ptr::eq::<NSView>(&***c, island))
    };
    // The editor is really mounted: its scroll view sits inside `island` (not only kept alive by
    // the peer), with its document view, the island is a direct subview of this host, and the
    // editor is in this window.
    let assert_attached =
        |scroll: &NSScrollView, text_view: &NSView, island: &NSView, when: &str| {
            let mut current: Option<Retained<NSView>> = unsafe { scroll.superview() };
            let mut inside = false;
            while let Some(candidate) = current {
                if std::ptr::eq::<NSView>(&*candidate, island) {
                    inside = true;
                    break;
                }
                current = unsafe { candidate.superview() };
            }
            assert!(
                inside,
                "{when}: the editor's scroll view is inside its island"
            );
            assert!(
                scroll
                    .documentView()
                    .is_some_and(|doc| std::ptr::eq::<NSView>(&*doc, text_view)),
                "{when}: the scroll view still holds the same text view"
            );
            assert!(
                unsafe { island.superview() }
                    .is_some_and(|parent| std::ptr::eq::<NSView>(&*parent, &**host)),
                "{when}: the island is a direct subview of the same host"
            );
            assert!(
                scroll
                    .window()
                    .is_some_and(|w| std::ptr::eq::<objc2_app_kit::NSWindow>(&*w, &*ns_window)),
                "{when}: the editor is in the same window"
            );
        };
    let assert_detached = |scroll: &NSScrollView, island: &NSView, when: &str| {
        assert!(!registered(island), "{when}: the island is dropped");
        assert!(
            unsafe { island.superview() }.is_none(),
            "{when}: the island is detached from the host"
        );
        assert!(
            scroll.window().is_none(),
            "{when}: the editor is no longer in the window"
        );
    };
    let first_responder_within = |view: &NSView| -> bool {
        let mut current: Option<Retained<NSView>> = ns_window
            .firstResponder()
            .and_then(|responder| responder.downcast::<NSView>().ok());
        while let Some(candidate) = current {
            if std::ptr::eq::<NSView>(&*candidate, view) {
                return true;
            }
            current = unsafe { candidate.superview() };
        }
        false
    };
    let host_is_first_responder = || {
        ns_window
            .firstResponder()
            .is_some_and(|r| std::ptr::eq::<NSResponder>(&*r, &***host))
    };
    assert_eq!(
        islands(),
        1,
        "only the shown editor has an island (a page collapsed from the start is never rendered)"
    );
    assert_attached(&scroll, &text_view, &island, "initially");

    // Document 1 focused, caret placed, scrolled down.
    assert!(area1.focus(), "focus() on document 1's editor");
    assert!(
        first_responder_within(&island),
        "document 1's editor is first responder"
    );
    let caret = NSRange::new(42, 0);
    text_view.setSelectedRange(caret);
    let clip = scroll.contentView();
    clip.scrollToPoint(NSPoint::new(0.0, 300.0));
    scroll.reflectScrolledClipView(&clip);
    let scrolled = clip.bounds().origin.y;
    assert!(scrolled > 0.0, "document 1 is scrolled ({scrolled})");
    let frame = island.frame();
    // At the moment the editor loses focus: is its island still shown, and is the window's
    // first responder already this host? Weak references, so the handler (owned by the Core
    // element, which the host's tree owns) does not keep the host or the window alive.
    let at_loss: Rc<Cell<Option<(bool, bool)>>> = Rc::new(Cell::new(None));
    let probe = Rc::clone(&at_loss);
    let (weak_island, weak_window, weak_host) = (
        objc2::rc::Weak::from_retained(&island),
        objc2::rc::Weak::from_retained(&ns_window),
        objc2::rc::Weak::from_retained(&host),
    );
    area1.register_routed_handler::<()>(
        "on_lost_focus",
        Box::new(move |_, _| {
            if probe.get().is_some() {
                return;
            }
            let shown = weak_island.load().is_some_and(|island| !island.isHidden());
            let host_first = match (weak_window.load(), weak_host.load()) {
                (Some(window), Some(host)) => window
                    .firstResponder()
                    .is_some_and(|r| std::ptr::eq::<NSResponder>(&*r, &***host)),
                _ => false,
            };
            probe.set(Some((shown, host_first)));
        }),
    );

    // Select document 2: page 1's wrapper collapses.
    page1.set_visibility(Visibility::Collapsed);
    page2.set_visibility(Visibility::Visible);
    settle();
    assert_eq!(
        at_loss.get(),
        Some((true, true)),
        "when the editor lost focus, its island was still shown and the host already first responder (shown, host first responder)"
    );
    assert!(
        registered(&island),
        "document 1's island is kept, not recreated"
    );
    assert_eq!(
        islands(),
        2,
        "document 2's editor gets its own island; none is dropped"
    );
    assert!(island.isHidden(), "document 1's island is setHidden");
    assert_attached(&scroll, &text_view, &island, "document 1 hidden");
    assert!(
        !first_responder_within(&island),
        "document 1's editor is no longer first responder"
    );
    assert!(
        host_is_first_responder(),
        "the first responder moved to the host"
    );
    let same_scroll: Retained<NSScrollView> = native(&area1);
    assert!(
        std::ptr::eq::<NSScrollView>(&*same_scroll, &*scroll),
        "document 1's NSScrollView is the same object"
    );
    let scroll2: Retained<NSScrollView> = native(&area2);
    let text_view2: Retained<NSView> = scroll2.documentView().expect("document 2's text view");
    let island2 = island_of(&scroll2);
    assert!(!island2.isHidden(), "document 2's island is shown");
    assert_attached(&scroll2, &text_view2, &island2, "document 2 shown");

    // Reselect document 1.
    page2.set_visibility(Visibility::Collapsed);
    page1.set_visibility(Visibility::Visible);
    settle();
    assert!(registered(&island), "the same island is used again");
    assert_eq!(islands(), 2, "document 2's island is kept, not dropped");
    assert!(!island.isHidden(), "document 1's island is shown again");
    assert_attached(&scroll, &text_view, &island, "document 1 shown again");
    assert!(island2.isHidden(), "document 2's island is now hidden");
    assert_attached(&scroll2, &text_view2, &island2, "document 2 hidden");
    let frame_again = island.frame();
    assert!(
        frame_again.origin.x == frame.origin.x
            && frame_again.origin.y == frame.origin.y
            && frame_again.size.width == frame.size.width
            && frame_again.size.height == frame.size.height,
        "shown again in place ({frame:?} -> {frame_again:?})"
    );
    let again: Retained<NSScrollView> = native(&area1);
    assert!(
        std::ptr::eq::<NSScrollView>(&*again, &*scroll),
        "the same NSScrollView is shown again"
    );
    assert_eq!(text_view.string().to_string(), text, "the text is kept");
    let selection = text_view.selectedRange();
    assert_eq!(
        (selection.location, selection.length),
        (caret.location, caret.length),
        "the caret is kept"
    );
    let scrolled_again = scroll.contentView().bounds().origin.y;
    assert_eq!(scrolled_again, scrolled, "the scroll position is kept");

    // Close document 1 while it is hidden: select document 2, then remove page 1 from the tree.
    page1.set_visibility(Visibility::Collapsed);
    page2.set_visibility(Visibility::Visible);
    settle();
    assert!(
        island.isHidden(),
        "document 1 is hidden before it is closed"
    );
    root.children()
        .remove(&(page1.clone() as Rc<dyn UIElementExt>));
    settle();
    assert_detached(&scroll, &island, "closed while hidden");
    assert_eq!(islands(), 1, "only document 2's island remains");
    assert!(registered(&island2), "document 2 keeps its island");
    assert!(!island2.isHidden(), "document 2 stays shown");
    assert_attached(
        &scroll2,
        &text_view2,
        &island2,
        "after closing hidden document 1",
    );
    let still: Retained<NSScrollView> = native(&area2);
    assert!(
        std::ptr::eq::<NSScrollView>(&*still, &*scroll2),
        "document 2's NSScrollView is the same object"
    );

    // Close document 2 while it is shown.
    root.children()
        .remove(&(page2.clone() as Rc<dyn UIElementExt>));
    settle();
    assert_detached(&scroll2, &island2, "closed while shown");
    assert_eq!(islands(), 0, "no island remains");
    window.close();
    eprintln!(
        "native_peer_runtime: PASS collapsed_page_native_hide_in_place (same island/NSScrollView/NSTextView mounted in host and window while hidden and shown, setHidden, host first responder while still shown at focus loss, text/caret {}/scroll {scrolled} kept, frame kept, detached on close while hidden and while shown)",
        caret.location
    );
}

/// #316 R9 (Issue #350 / PR #354): `focus()` on an element under a `Collapsed` ancestor is refused
/// and changes nothing. With a visible A focused, `B.focus()` returns `false`, A keeps the Core
/// focus and the window keeps the same first responder, and no focus event fires; once B's
/// ancestor is visible again, `B.focus()` succeeds. Checked for every pairing of a self-drawn tab
/// stop and a native control (TextBox) as A and B. B was shown before it collapsed, so a native B
/// has an island hidden in place. The refusal is checked through `focus()` (Core refuses first)
/// and again straight through the AppKit `FocusHost` registered on the tree, so the host's own
/// guard is exercised as well.
fn refused_focus_keeps_the_native_focus() {
    use crate::host::TreeHost;
    use elwindui_core::layout::Visibility;
    use objc2_app_kit::{NSResponder, NSTextField, NSView};

    let same = |a: &Rc<dyn UIElementExt>, b: &Rc<dyn UIElementExt>| {
        std::ptr::eq(Rc::as_ptr(a) as *const (), Rc::as_ptr(b) as *const ())
    };
    fn counter<T: UIElementExt>(element: &Rc<T>, event: &'static str) -> Rc<Cell<u32>> {
        let count = Rc::new(Cell::new(0_u32));
        let cb = Rc::clone(&count);
        element.register_routed_handler::<()>(event, Box::new(move |_, _| cb.set(cb.get() + 1)));
        count
    }
    type Made = (
        Rc<dyn UIElementExt>,
        Option<Rc<TextBox>>,
        Rc<Cell<u32>>,
        Rc<Cell<u32>>,
    );
    // (element, its TextBox if native, got-focus count, lost-focus count)
    fn make(native: bool) -> Made {
        if native {
            let field = TextBox::new();
            let (got, lost) = (
                counter(&field, "on_got_focus"),
                counter(&field, "on_lost_focus"),
            );
            (
                field.clone() as Rc<dyn UIElementExt>,
                Some(field),
                got,
                lost,
            )
        } else {
            let pad = VerticalLayout::new();
            pad.set_tab_stop(true);
            pad.set_height(24.0);
            let (got, lost) = (
                counter(&pad, "on_got_focus"),
                counter(&pad, "on_lost_focus"),
            );
            (pad as Rc<dyn UIElementExt>, None, got, lost)
        }
    }
    let mut cases = Vec::new();
    for (a_native, b_native) in [(false, false), (false, true), (true, false), (true, true)] {
        let kind = |native: bool| if native { "native" } else { "self-drawn" };
        let (a, a_field, a_got, a_lost) = make(a_native);
        let (b, b_field, b_got, b_lost) = make(b_native);
        // A native field only locates the host and window; it never takes focus here.
        let anchor = TextBox::new();
        let wrapper = VerticalLayout::new();
        wrapper.children().add(b.clone());
        let root = VerticalLayout::new();
        root.children().add(anchor.clone() as Rc<dyn UIElementExt>);
        root.children().add(a.clone());
        root.children().add(wrapper.clone() as Rc<dyn UIElementExt>);
        let window = Window::new();
        window.set_content(root.clone() as Rc<dyn UIElementExt>);
        window.__window_peer();
        let anchor_ns: Retained<NSTextField> = native(&anchor);
        let host = {
            let mut view: Option<Retained<NSView>> = unsafe { anchor_ns.superview() };
            loop {
                let current = view.expect("the anchor sits under a TreeHost");
                match current.downcast::<TreeHost>() {
                    Ok(host) => break host,
                    Err(current) => view = unsafe { current.superview() },
                }
            }
        };
        let settle = || {
            for _ in 0..3 {
                host.setNeedsLayout(true);
                host.layoutSubtreeIfNeeded();
            }
        };
        settle();
        let ns_window = anchor_ns.window().expect("the anchor is in the window");
        ns_window.makeKeyAndOrderFront(None);
        let first_responder = || -> usize {
            ns_window
                .firstResponder()
                .map(|r| Retained::as_ptr(&r) as *const NSResponder as usize)
                .unwrap_or(0)
        };
        let first_responder_within = |view: &NSView| -> bool {
            let mut current: Option<Retained<NSView>> = ns_window
                .firstResponder()
                .and_then(|responder| responder.downcast::<NSView>().ok());
            while let Some(candidate) = current {
                if std::ptr::eq::<NSView>(&*candidate, view) {
                    return true;
                }
                current = unsafe { candidate.superview() };
            }
            false
        };
        let host_is_first_responder = || {
            ns_window
                .firstResponder()
                .is_some_and(|r| std::ptr::eq::<NSResponder>(&*r, &***host))
        };
        let label = format!("A {} / B {}", kind(a_native), kind(b_native));

        // (under this host, in this window, some ancestor up to the host hidden)
        let placement = |view: &NSView| -> (bool, bool, bool) {
            let mut current: Option<Retained<NSView>> = unsafe { view.superview() };
            let (mut under_host, mut hidden) = (false, view.isHidden());
            while let Some(candidate) = current {
                if std::ptr::eq::<NSView>(&*candidate, &**host) {
                    under_host = true;
                    break;
                }
                hidden |= candidate.isHidden();
                current = unsafe { candidate.superview() };
            }
            let in_window = view
                .window()
                .is_some_and(|w| std::ptr::eq::<objc2_app_kit::NSWindow>(&*w, &*ns_window));
            (under_host, in_window, hidden)
        };
        let a_view: Option<Retained<NSTextField>> = a_field.as_ref().map(|field| native(field));
        let b_view: Option<Retained<NSTextField>> = b_field.as_ref().map(|field| native(field));

        // B was shown, then its ancestor collapses: a native B stays mounted, hidden in place.
        if let Some(b_view) = &b_view {
            assert_eq!(
                placement(b_view),
                (true, true, false),
                "{label}: native B is shown under this host and window before collapsing (under host, in window, hidden)"
            );
        }
        wrapper.set_visibility(Visibility::Collapsed);
        settle();
        if let Some(b_view) = &b_view {
            assert_eq!(
                placement(b_view),
                (true, true, true),
                "{label}: the collapsed native B is hidden in place under the same host and window (under host, in window, hidden)"
            );
        }

        // A focused.
        assert!(a.focus(), "{label}: focus() on visible A");
        assert!(
            host.focused_element().is_some_and(|f| same(&f, &a)),
            "{label}: A holds the Core focus"
        );
        // A's native field (through the window's shared field editor, which sits inside the
        // field while it edits), or the host for a self-drawn A.
        let a_holds_first_responder = || match &a_view {
            Some(a_view) => first_responder_within(a_view),
            None => host_is_first_responder(),
        };
        assert!(
            a_holds_first_responder(),
            "{label}: A's field (native) or the host (self-drawn) is first responder"
        );
        let responder_before = first_responder();
        let counts = || (a_got.get(), a_lost.get(), b_got.get(), b_lost.get());
        let before = counts();
        assert_eq!(before, (1, 0, 0, 0), "{label}: A got focus once");
        let assert_unchanged = |path: &str| {
            assert!(
                host.focused_element().is_some_and(|f| same(&f, &a)),
                "{label} ({path}): A keeps the Core focus"
            );
            assert_eq!(
                first_responder(),
                responder_before,
                "{label} ({path}): the window's first responder is the same object"
            );
            assert!(
                a_holds_first_responder(),
                "{label} ({path}): it is still A's field (native) or the host (self-drawn)"
            );
            if let Some(b_view) = &b_view {
                assert!(
                    !first_responder_within(b_view),
                    "{label} ({path}): the hidden native B is not first responder"
                );
            }
            assert_eq!(counts(), before, "{label} ({path}): no focus event fires");
        };

        // B under the collapsed ancestor, through the public focus(): Core refuses first.
        assert!(!b.focus(), "{label}: focus() on collapsed B returns false");
        assert_unchanged("focus()");
        // The same request straight to the FocusHost the AppKit host registered on this tree,
        // past Core's guard: the host itself must refuse before it touches the first responder.
        // Found as Core's `request_focus` finds it (the outermost `focus_host` on B's visual
        // ancestry), each `RefCell` borrow released before the call.
        let focus_host: Rc<dyn FocusHost> = {
            let mut found: Option<Rc<dyn FocusHost>> = None;
            let mut current = Some(Rc::clone(&b));
            while let Some(element) = current {
                let own = element.as_ui_element().focus_host.borrow().clone();
                found = own.or(found);
                current = element.visual_parent();
            }
            found.expect("the AppKit host registered a FocusHost on the tree")
        };
        assert!(
            !focus_host.request_focus(&b),
            "{label}: the registered AppKit focus host refuses collapsed B"
        );
        assert_unchanged("FocusHost::request_focus");

        // B visible again: focus() succeeds.
        wrapper.set_visibility(Visibility::Visible);
        settle();
        assert!(
            b.focus(),
            "{label}: focus() on B succeeds once it is visible"
        );
        assert!(
            host.focused_element().is_some_and(|f| same(&f, &b)),
            "{label}: B holds the Core focus"
        );
        match &b_view {
            Some(b_view) => assert!(
                first_responder_within(b_view),
                "{label}: B's native field is first responder"
            ),
            None => assert!(
                host_is_first_responder(),
                "{label}: the host is first responder for self-drawn B"
            ),
        }
        assert_eq!(
            counts(),
            (1, 1, 1, 0),
            "{label}: A loses focus once, B gets it once"
        );
        window.close();
        cases.push(label);
    }
    eprintln!(
        "native_peer_runtime: PASS refused_focus_keeps_native_focus ({}: native B hidden in place; focus() and the registered AppKit FocusHost both refuse, Core focus, first responder object and A's field unchanged, no events; visible again -> focused)",
        cases.join(", ")
    );
}

/// Issue #381: Tab and Shift+Tab typed while a native text control (`TextBox`, `PasswordBox`,
/// `TextArea`) is first responder move Core focus like Tab on the host. The editor's
/// `insertTab:`/`insertBacktab:` goes to Core's traversal through the enclosing `TreeHost`, so a
/// self-drawn tab stop is reached, the first responder follows, got/lost fire once, and no tab
/// character is inserted. An `on_key_down` handler that marks Tab handled keeps focus, and Enter
/// in a `TextBox` still submits.
fn tab_from_a_native_text_control_moves_core_focus() {
    use crate::host::TreeHost;
    use elwindui_core::input::{FocusState, Key, KeyEventArgs, RoutedEventArgs};
    use objc2_app_kit::{
        NSEvent, NSEventModifierFlags, NSEventType, NSResponder, NSTextField, NSView,
    };
    use objc2_foundation::NSPoint;

    #[derive(Clone, Copy, Debug)]
    enum Kind {
        TextBox,
        PasswordBox,
        TextArea,
    }
    type Counts = Rc<Cell<(u32, u32)>>;
    fn counted<T: UIElementExt>(element: &Rc<T>) -> Counts {
        let counts: Counts = Rc::new(Cell::new((0, 0)));
        let got = Rc::clone(&counts);
        element.register_routed_handler::<()>(
            "on_got_focus",
            Box::new(move |_, _| got.set((got.get().0 + 1, got.get().1))),
        );
        let lost = Rc::clone(&counts);
        element.register_routed_handler::<()>(
            "on_lost_focus",
            Box::new(move |_, _| lost.set((lost.get().0, lost.get().1 + 1))),
        );
        counts
    }
    let same = |a: &Rc<dyn UIElementExt>, b: &Rc<dyn UIElementExt>| {
        std::ptr::eq(Rc::as_ptr(a).cast::<()>(), Rc::as_ptr(b).cast::<()>())
    };

    let mut cases = Vec::new();
    for kind in [Kind::TextBox, Kind::PasswordBox, Kind::TextArea] {
        let label = format!("{kind:?}");
        let before = VerticalLayout::new();
        before.set_tab_stop(true);
        before.set_height(24.0);
        let after = VerticalLayout::new();
        after.set_tab_stop(true);
        after.set_height(24.0);
        let next_native = TextBox::new();
        // (element, the view that edits it, its text, its key handler's Tab / Enter count)
        let tab_handled = Rc::new(Cell::new(false));
        let keys = Rc::new(Cell::new((0_u32, 0_u32)));
        let on_key = {
            let (tab_handled, keys) = (Rc::clone(&tab_handled), Rc::clone(&keys));
            move |e: &KeyEventArgs, args: &RoutedEventArgs| {
                let (tabs, enters) = keys.get();
                match e.key {
                    Key::Tab => {
                        keys.set((tabs + 1, enters));
                        if tab_handled.get() {
                            args.handled.set(true);
                        }
                    }
                    Key::Enter => keys.set((tabs, enters + 1)),
                    _ => {}
                }
            }
        };
        let (control, editor, text, counts): (
            Rc<dyn UIElementExt>,
            Retained<NSView>,
            Box<dyn Fn() -> String>,
            Counts,
        ) = match kind {
            Kind::TextBox | Kind::PasswordBox => {
                let (element, field, counts): (
                    Rc<dyn UIElementExt>,
                    Retained<NSTextField>,
                    Counts,
                ) = if let Kind::TextBox = kind {
                    let control = TextBox::new();
                    control.register_routed_handler::<KeyEventArgs>(
                        "on_key_down",
                        Box::new(on_key.clone()),
                    );
                    let counts = counted(&control);
                    let field = native(&control);
                    (control as Rc<dyn UIElementExt>, field, counts)
                } else {
                    let control = PasswordBox::new();
                    control.register_routed_handler::<KeyEventArgs>(
                        "on_key_down",
                        Box::new(on_key.clone()),
                    );
                    let counts = counted(&control);
                    let field = native(&control);
                    (control as Rc<dyn UIElementExt>, field, counts)
                };
                let text_field = field.clone();
                (
                    element,
                    Retained::into_super(Retained::into_super(field)),
                    Box::new(move || text_field.stringValue().to_string()),
                    counts,
                )
            }
            Kind::TextArea => {
                let control = TextArea::new();
                control.register_routed_handler::<KeyEventArgs>("on_key_down", Box::new(on_key));
                let counts = counted(&control);
                let scroll: Retained<NSScrollView> = native(&control);
                let text_view: Retained<NSTextView> = unsafe {
                    Retained::cast_unchecked(scroll.documentView().expect("TextArea document view"))
                };
                let reader = text_view.clone();
                (
                    control as Rc<dyn UIElementExt>,
                    Retained::into_super(Retained::into_super(text_view)),
                    Box::new(move || reader.string().to_string()),
                    counts,
                )
            }
        };
        let before_counts = counted(&before);
        let after_counts = counted(&after);
        let root = VerticalLayout::new();
        root.children().add(before.clone() as Rc<dyn UIElementExt>);
        root.children().add(Rc::clone(&control));
        root.children().add(after.clone() as Rc<dyn UIElementExt>);
        root.children()
            .add(next_native.clone() as Rc<dyn UIElementExt>);
        let window = Window::new();
        window.set_content(root as Rc<dyn UIElementExt>);
        window.__window_peer();
        let host = {
            let mut view: Option<Retained<NSView>> = unsafe { editor.superview() };
            loop {
                let current = view.expect("the control sits under a TreeHost");
                match current.downcast::<TreeHost>() {
                    Ok(host) => break host,
                    Err(current) => view = unsafe { current.superview() },
                }
            }
        };
        let settle = || {
            for _ in 0..3 {
                host.setNeedsLayout(true);
                host.layoutSubtreeIfNeeded();
            }
        };
        settle();
        let ns_window = editor
            .window()
            .expect("the control is in the Window's view tree");
        ns_window.makeKeyAndOrderFront(None);
        let send = |code: u16, chars: &str, flags: NSEventModifierFlags| {
            let chars = NSString::from_str(chars);
            ns_window.sendEvent(
                &NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    NSEventType::KeyDown,
                    NSPoint::new(0.0, 0.0),
                    flags,
                    0.0,
                    ns_window.windowNumber(),
                    None,
                    &chars,
                    &chars,
                    false,
                    code,
                )
                .expect("synthetic key event"),
            );
        };
        let tab = |shift: bool| {
            if shift {
                send(48, "\u{19}", NSEventModifierFlags::Shift);
            } else {
                send(48, "\t", NSEventModifierFlags::empty());
            }
        };
        let within = |view: &NSView| -> bool {
            let mut current: Option<Retained<NSView>> = ns_window
                .firstResponder()
                .and_then(|responder| responder.downcast::<NSView>().ok());
            while let Some(candidate) = current {
                if std::ptr::eq::<NSView>(&*candidate, view) {
                    return true;
                }
                current = unsafe { candidate.superview() };
            }
            false
        };
        let host_is_first_responder = || {
            ns_window
                .firstResponder()
                .is_some_and(|r| std::ptr::eq::<NSResponder>(&*r, &***host))
        };
        let focused_is = |element: &Rc<dyn UIElementExt>| {
            host.focused_element().is_some_and(|f| same(&f, element))
        };
        // Focus the control and type into it, so its editor is really first responder.
        let enter_control = |expect_counts: (u32, u32)| {
            assert!(control.focus(), "{label}: focus() on the control");
            assert!(
                within(&editor),
                "{label}: the control's editor is first responder"
            );
            assert_eq!(
                counts.get(),
                expect_counts,
                "{label}: the control got focus"
            );
        };

        // Tab: into the self-drawn stop after it.
        enter_control((1, 0));
        send(0, "a", NSEventModifierFlags::empty());
        assert_eq!(text(), "a", "{label}: a typed key reaches the control");
        tab(false);
        assert!(
            focused_is(&(after.clone() as Rc<dyn UIElementExt>)),
            "{label}: Tab focuses the next (self-drawn) stop"
        );
        assert_eq!(
            after.focus_state(),
            FocusState::Keyboard,
            "{label}: ... by keyboard"
        );
        assert!(
            host_is_first_responder(),
            "{label}: Tab makes the host first responder"
        );
        assert_eq!(
            counts.get(),
            (1, 1),
            "{label}: the control loses focus once"
        );
        assert_eq!(
            after_counts.get(),
            (1, 0),
            "{label}: the next stop gets focus once"
        );
        assert_eq!(text(), "a", "{label}: Tab inserts no tab character");
        assert_eq!(keys.get().0, 1, "{label}: on_key_down saw the Tab first");

        // Shift+Tab: into the self-drawn stop before it.
        enter_control((2, 1));
        tab(true);
        assert!(
            focused_is(&(before.clone() as Rc<dyn UIElementExt>)),
            "{label}: Shift+Tab focuses the previous (self-drawn) stop"
        );
        assert!(
            host_is_first_responder(),
            "{label}: Shift+Tab makes the host first responder"
        );
        assert_eq!(
            counts.get(),
            (2, 2),
            "{label}: the control loses focus once more"
        );
        assert_eq!(
            before_counts.get(),
            (1, 0),
            "{label}: the previous stop gets focus once"
        );
        assert_eq!(text(), "a", "{label}: Shift+Tab inserts no tab character");

        // Tab onto a native stop: the next native TextBox's field becomes first responder.
        after.set_tab_stop(false);
        enter_control((3, 2));
        tab(false);
        let next_field: Retained<NSTextField> = native(&next_native);
        assert!(
            focused_is(&(next_native.clone() as Rc<dyn UIElementExt>)),
            "{label}: Tab focuses the next native stop"
        );
        assert!(
            within(&next_field),
            "{label}: its field becomes first responder"
        );
        send(6, "z", NSEventModifierFlags::empty());
        assert_eq!(
            next_field.stringValue().to_string(),
            "z",
            "{label}: the key typed after Tab reaches the next native stop"
        );
        assert_eq!(text(), "a", "{label}: the control's text is unchanged");
        after.set_tab_stop(true);

        // A handler that marks Tab handled keeps focus on the control.
        tab_handled.set(true);
        enter_control((4, 3));
        let responder = ns_window
            .firstResponder()
            .map(|r| Retained::as_ptr(&r) as usize);
        tab(false);
        assert!(
            focused_is(&control),
            "{label}: a handled Tab leaves focus on the control"
        );
        assert_eq!(
            ns_window
                .firstResponder()
                .map(|r| Retained::as_ptr(&r) as usize),
            responder,
            "{label}: ... and the first responder"
        );
        assert_eq!(
            counts.get(),
            (4, 3),
            "{label}: no focus event for a handled Tab"
        );
        assert_eq!(
            text(),
            "a",
            "{label}: a handled Tab inserts no tab character"
        );
        tab_handled.set(false);

        // Enter in a TextBox still submits (on_key_down Enter) and keeps focus.
        if let Kind::TextBox = kind {
            let enters = keys.get().1;
            send(36, "\r", NSEventModifierFlags::empty());
            assert_eq!(keys.get().1, enters + 1, "{label}: Enter still submits");
            assert!(focused_is(&control), "{label}: Enter does not move focus");
        }
        window.close();
        cases.push(label);
    }
    eprintln!(
        "native_peer_runtime: PASS tab_from_native_text_moves_core_focus ({}: Tab / Shift+Tab reach self-drawn and native stops, first responder follows, got/lost once, no tab inserted, handled Tab stays, Enter submits)",
        cases.join(", ")
    );
}

/// Issue #393: a control's `fittingSize` is provisional until its own AppKit layout has run in the
/// window, so Core must end up with the settled size: at first layout (measured before the window
/// exists), after content changes, and after a backing change, without endless passes.
fn native_controls_settle_on_their_final_size() {
    use crate::host::TreeHost;
    use elwindui_core::base::Size;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let buttons: Vec<Rc<Button>> = ["Tools", "Display", "Mono"]
        .into_iter()
        .map(|text| {
            let button = Button::new();
            button.set_text(text);
            button
        })
        .collect();
    let check = CheckBox::new();
    check.set_text("Check me");
    let radio = RadioButton::new();
    radio.set_text("Radio one");
    let row = HorizontalLayout::new();
    for button in &buttons {
        row.children().add(button.clone() as Rc<dyn UIElementExt>);
    }
    row.children().add(check.clone() as Rc<dyn UIElementExt>);
    row.children().add(radio.clone() as Rc<dyn UIElementExt>);
    let dropdown = Dropdown::new();
    let dropdown_items = |texts: &[&str]| -> Vec<Rc<DropdownItem>> {
        texts
            .iter()
            .map(|text| {
                let item = DropdownItem::new();
                item.set_text(text);
                item
            })
            .collect()
    };
    dropdown.set_items(dropdown_items(&["Small", "Medium"]));
    row.children().add(dropdown.clone() as Rc<dyn UIElementExt>);

    let mut controls: Vec<(String, Rc<dyn UIElementExt>, Retained<NSView>)> = buttons
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let element = b.clone() as Rc<dyn UIElementExt>;
            (format!("button {i}"), element, native(b))
        })
        .collect();
    controls.push(("check".into(), check.clone(), native(&check)));
    controls.push(("radio".into(), radio.clone(), native(&radio)));
    controls.push(("dropdown".into(), dropdown.clone(), native(&dropdown)));

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(crate::ffi::mtm()),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(640.0, 120.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let host = TreeHost::new();
    host.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(640.0, 120.0),
    ));
    host.set_tree(row as Rc<dyn UIElementExt>);
    host.setNeedsLayout(true);
    host.layoutSubtreeIfNeeded();
    let sizes = || -> Vec<Size> {
        controls
            .iter()
            .map(|(name, element, _)| {
                element
                    .measured_size()
                    .unwrap_or_else(|| panic!("{name} is not measured"))
            })
            .collect()
    };
    let detached = sizes();

    window.setContentView(Some(&host));
    // One host update must be enough. `layout()` is called directly because
    // `layoutSubtreeIfNeeded` may run it several times and hide an update that left work behind.
    let settle = |step: &str| {
        host.layout();
        for (name, element, view) in &controls {
            view.layoutSubtreeIfNeeded();
            let fitting = view.fittingSize();
            let expected = Size {
                width: fitting.width as f32,
                height: fitting.height as f32,
            };
            assert_eq!(
                element.measured_size(),
                Some(expected),
                "{step}: {name} keeps a provisional size"
            );
        }
    };
    // The update that settled the sizes also checked them: the next unchanged pass measures nothing
    // and reads no native size.
    let idle = |step: &str| {
        crate::ffi::take_fitting_size_queries();
        host.layout();
        if std::env::var_os("ELWINDUI_LAYOUT_CACHE").is_none() {
            // `verify` adds a full pass of its own to both counts.
            assert_eq!(layout_override_counts().measure, 0, "{step}: an idle pass");
            assert_eq!(
                crate::ffi::take_fitting_size_queries(),
                0,
                "{step}: native size queries of an idle pass"
            );
        }
    };
    settle("first layout");
    idle("first layout");
    let first = sizes();

    // A content change makes the size provisional again.
    for text in ["System", "Mono", "Display", "Tools", "Reset layout"] {
        buttons[0].set_text(text);
        settle(text);
        idle(text);
    }
    check.set_text("Another label");
    settle("check box text");
    idle("check box text");
    TextStyleOwner::set_font_size(buttons[1].as_native_control(), 17.0);
    settle("font size");
    idle("font size");
    let dropdown_width = dropdown.measured_size().expect("measured").width;
    dropdown.set_items(dropdown_items(&["Small", "A considerably wider item"]));
    settle("dropdown items");
    idle("dropdown items");
    assert!(
        dropdown.measured_size().expect("measured").width > dropdown_width,
        "the wider item widens the dropdown"
    );

    host.viewDidChangeBackingProperties();
    settle("backing change");
    idle("backing change");

    // Leaving the window, as a deselected tab page does, makes AppKit report provisional sizes
    // again. They do not replace the settled ones, also where a control is measured again.
    let settled = sizes();
    window.setContentView(None);
    host.layout();
    assert_eq!(sizes(), settled, "detached sizes");
    for (_, element, _) in &controls {
        element.invalidate_measure();
    }
    host.layout();
    assert_eq!(sizes(), settled, "detached sizes, measured again");
    window.setContentView(Some(&host));
    settle("reattach");
    idle("reattach");
    assert_eq!(sizes(), settled, "reattached sizes");

    let scale = window.backingScaleFactor();
    window.close();
    eprintln!(
        "native_peer_runtime: PASS native_controls_settle (scale {scale}, widths {:?} -> {:?}, text, font, items and backing changes settle, idle passes measure and query 0)",
        detached.iter().map(|s| s.width).collect::<Vec<_>>(),
        first.iter().map(|s| s.width).collect::<Vec<_>>(),
    );
}

/// Issue #393: the native controls of every `TabView` page are at their settled size on the first
/// visit and after leaving and coming back, when AppKit has detached and re-attached the page.
/// Under `ELWINDUI_LAYOUT_CACHE=verify` a stale reused size panics here too.
fn tab_pages_keep_settled_native_sizes() {
    use crate::host::TreeHost;
    use elwindui_core::base::Size;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let row = |controls: &[Rc<dyn UIElementExt>]| -> Rc<dyn UIElementExt> {
        let row = HorizontalLayout::new();
        for control in controls {
            row.children().add(control.clone());
        }
        row
    };
    let button = |text: &str| {
        let button = Button::new();
        button.set_text(text);
        button
    };
    let (primary, default) = (button("Primary"), button("Default (press Return)"));
    default.set_is_default(true);
    let check = CheckBox::new();
    check.set_text("Check me");
    let radio = RadioButton::new();
    radio.set_text("Radio one");
    let dropdown = Dropdown::new();
    let items = ["Small", "Medium"].map(|text| {
        let item = DropdownItem::new();
        item.set_text(text);
        item
    });
    dropdown.set_items(items.to_vec());
    let toggle = button("Toggle range");
    let pages: Vec<Vec<(Rc<dyn UIElementExt>, Retained<NSView>)>> = vec![
        vec![
            (primary.clone(), native(&primary)),
            (default.clone(), native(&default)),
        ],
        vec![
            (check.clone(), native(&check)),
            (radio.clone(), native(&radio)),
        ],
        vec![
            (dropdown.clone(), native(&dropdown)),
            (toggle.clone(), native(&toggle)),
        ],
    ];

    let tab_view = TabView::new();
    let mut items = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let item = TabViewItem::new();
        item.set_header(&format!("Page {index}"));
        let controls: Vec<_> = page.iter().map(|(element, _)| element.clone()).collect();
        item.set_content(row(&controls));
        items.push(item);
    }
    tab_view.set_children(items);
    tab_view.set_selected_index(0);

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(crate::ffi::mtm()),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(640.0, 200.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    host.set_tree(tab_view.clone() as Rc<dyn UIElementExt>);

    let select = |index: usize| {
        tab_view.set_selected_index(index);
        window.layoutIfNeeded();
    };
    let sizes = |index: usize| -> Vec<Option<Size>> {
        pages[index]
            .iter()
            .map(|(element, _)| element.measured_size())
            .collect()
    };
    // Every control of the shown page is at the size AppKit settles on.
    let check_page = |step: &str, index: usize| {
        for (control, (element, view)) in pages[index].iter().enumerate() {
            assert!(view.window().is_some(), "{step}: page {index} is shown");
            view.layoutSubtreeIfNeeded();
            let fitting = view.fittingSize();
            assert_eq!(
                element.measured_size(),
                Some(Size {
                    width: fitting.width as f32,
                    height: fitting.height as f32,
                }),
                "{step}: page {index} control {control}"
            );
        }
    };
    for (visit, index) in [0, 1, 2, 0, 1, 2, 0].into_iter().enumerate() {
        tab_view.set_selected_index(index);
        // A width change also relayouts the page, as resizing the window does.
        window.setContentSize(NSSize::new(640.0 - visit as f64, 200.0));
        window.layoutIfNeeded();
        check_page(&format!("visit {visit}"), index);
    }

    // PR #395 review: content that changes while its page is shown can be read at its settled size
    // at once, so no provisional reading of it was ever seen. Coming back at the same size reuses
    // the result, and a full pass (`verify`) must agree although the page is measured before its
    // controls are in the window again.
    let changes: [(&str, usize, &dyn Fn()); 6] = [
        ("button text", 0, &|| primary.set_text("Display")),
        ("button font", 0, &|| {
            TextStyleOwner::set_font_size(default.as_native_control(), 17.0)
        }),
        ("check box text", 1, &|| check.set_text("Another label")),
        ("radio button text", 1, &|| radio.set_text("Mono")),
        ("dropdown items", 2, &|| {
            let item = DropdownItem::new();
            item.set_text("A considerably wider item");
            dropdown.set_items(vec![item]);
        }),
        ("button text again", 2, &|| toggle.set_text("Tools")),
    ];
    for (name, index, change) in changes {
        let other = (index + 1) % pages.len();
        select(index);
        let before = sizes(index);
        change();
        window.layoutIfNeeded();
        check_page(&format!("{name}, shown"), index);
        let shown = sizes(index);
        assert_ne!(before, shown, "{name}: changes a size");
        for round in 0..2 {
            select(other);
            select(index);
            assert_eq!(sizes(index), shown, "{name}: revisit {round}");
            check_page(&format!("{name}, revisit {round}"), index);
        }
    }
    // A change made while the page is hidden must not reuse the size of the old content.
    select(1);
    let hidden_before = sizes(0);
    primary.set_text("A longer caption");
    select(0);
    assert_ne!(sizes(0), hidden_before, "changed while hidden");
    check_page("changed while hidden", 0);
    window.close();
    eprintln!(
        "native_peer_runtime: PASS tab_pages_keep_settled_native_sizes (3 pages, 7 visits, 6 changes while shown with 2 revisits each, 1 change while hidden)"
    );
}

thread_local! {
    /// How `ScriptedFittingSize` answers: the width of the n-th `fittingSize` read.
    static SCRIPTED_WIDTH: RefCell<Box<dyn Fn(u32) -> f64>> = RefCell::new(Box::new(|_| 0.0));
    static SCRIPTED_READS: Cell<u32> = const { Cell::new(0) };
    /// Runs once, when the scripted view gets a frame after this many reads (inside the replay).
    static SCRIPTED_FRAME_HOOK: RefCell<Option<(u32, Box<dyn Fn()>)>> = const { RefCell::new(None) };
}

/// Makes `view` answer `fittingSize` from `SCRIPTED_WIDTH`, through a subclass without state.
fn script_fitting_size(view: &objc2_app_kit::NSView) {
    use objc2::runtime::{AnyClass, ClassBuilder, Sel};
    use objc2::sel;
    use objc2_foundation::{NSRect, NSSize};

    extern "C-unwind" fn fitting_size(_this: &AnyObject, _cmd: Sel) -> NSSize {
        let read = SCRIPTED_READS.with(|reads| reads.replace(reads.get() + 1));
        NSSize::new(SCRIPTED_WIDTH.with(|width| width.borrow()(read)), 24.0)
    }
    extern "C-unwind" fn set_frame(this: &AnyObject, _cmd: Sel, frame: NSRect) {
        // SAFETY: `this` is an instance of the subclass registered below.
        let _: () = unsafe { msg_send![super(this, scripted_superclass(this)), setFrame: frame] };
        let hook = SCRIPTED_FRAME_HOOK.with(|hook| {
            let due = hook
                .borrow()
                .as_ref()
                .is_some_and(|(reads, _)| *reads == SCRIPTED_READS.get());
            due.then(|| hook.borrow_mut().take()).flatten()
        });
        if let Some((_, hook)) = hook {
            hook();
        }
    }
    fn scripted_superclass(this: &AnyObject) -> &'static AnyClass {
        this.class()
            .superclass()
            .expect("a subclass of the control")
    }
    let object: &AnyObject = view;
    let mut builder = ClassBuilder::new(c"ElwinduiScriptedFittingSize", object.class())
        .expect("the class is registered once");
    // SAFETY: the signatures are those of `-[NSView fittingSize]` and `-[NSView setFrame:]`.
    unsafe {
        builder.add_method(
            sel!(fittingSize),
            fitting_size as extern "C-unwind" fn(_, _) -> _,
        );
        builder.add_method(sel!(setFrame:), set_frame as extern "C-unwind" fn(_, _, _));
    }
    let class: &AnyClass = builder.register();
    // SAFETY: a direct subclass of the object's own class that adds no instance variable.
    unsafe { AnyObject::set_class(object, class) };
}

/// Issue #393 (PR #395 review): the update that corrects a provisional size also checks the
/// corrected one, so the next unchanged pass reads no native size. A size that never settles ends
/// the update after a fixed number of passes and stays invalid for the next one.
fn one_update_checks_its_corrected_native_sizes() {
    use crate::host::TreeHost;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(640.0, 120.0));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(crate::ffi::mtm()),
            frame,
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    let verify = std::env::var_os("ELWINDUI_LAYOUT_CACHE").is_some();
    // The native size reads of one host update.
    let update = || {
        crate::ffi::take_fitting_size_queries();
        host.layout();
        crate::ffi::take_fitting_size_queries()
    };
    let button = Button::new();
    button.set_text("Display");
    let row = HorizontalLayout::new();
    row.children().add(button.clone() as Rc<dyn UIElementExt>);
    let other = TextBlock::new();
    other.set_text("a");
    row.children().add(other.clone() as Rc<dyn UIElementExt>);
    // An element whose new text no pass has measured yet has no measured size.
    let other_width = || other.measured_size().map_or(0.0, |size| size.width);
    let width = || button.measured_size().expect("measured").width;

    // The real control: `set_tree` runs one update, which measures it first and attaches it to the
    // window later in the same pass.
    host.set_tree(row as Rc<dyn UIElementExt>);
    let view: Retained<NSView> = native(&button);
    assert_eq!(width() as f64, view.fittingSize().width, "first update");
    if !verify {
        assert_eq!(update(), 0, "the first update left a size unchecked");
    }

    // The scripted sizes change between reads, which the full pass of `verify` rejects by design.
    if verify {
        window.close();
        eprintln!(
            "native_peer_runtime: PASS one_update_checks_its_corrected_native_sizes (first update; scripted sizes skipped under ELWINDUI_LAYOUT_CACHE)"
        );
        return;
    }

    // From here on, reads alternate between Measure and the check.
    script_fitting_size(&view);
    let script = |answer: Box<dyn Fn(u32) -> f64>| {
        SCRIPTED_READS.set(0);
        SCRIPTED_WIDTH.with(|width| *width.borrow_mut() = answer);
        button.invalidate_measure();
    };
    // Every Measure makes the control provisional again, as reapplying its text style may.
    script(Box::new(|read| if read % 2 == 0 { 100.0 } else { 99.5 }));
    assert_eq!(update(), 4, "measure, check, measure, check");
    assert_eq!(width(), 99.5);
    assert_eq!(update(), 0, "provisional again: an idle pass");

    // The same provisional reading now settles elsewhere: the remembered size is wrong.
    script(Box::new(|read| if read % 2 == 0 { 100.0 } else { 98.5 }));
    assert_eq!(update(), 4, "a wrong guess is corrected in one more pass");
    assert_eq!(width(), 98.5);
    assert_eq!(update(), 0, "wrong guess: an idle pass");

    // Never settles: the update ends, says so, and the owner stays invalid.
    script(Box::new(|read| 100.0 + read as f64));
    let reads = update();
    assert_eq!(reads, 8, "one pass and three corrections, each checked");
    assert!(
        host.native_measurements_unsettled(),
        "reported as unsettled"
    );
    // A flush before a read of geometry is not an update; one with another request is.
    SCRIPTED_READS.set(0);
    for _ in 0..3 {
        button.flush_interactive_relayout();
    }
    assert_eq!(SCRIPTED_READS.get(), 0, "nothing new to flush");
    button.invalidate_render();
    button.flush_interactive_relayout();
    host.request_appearance_repaint();
    button.flush_interactive_relayout();
    assert_eq!(SCRIPTED_READS.get(), 0, "painting moves nothing");
    button.invalidate_arrange();
    button.flush_interactive_relayout();
    assert_eq!(SCRIPTED_READS.get(), 8, "a new request is flushed");
    SCRIPTED_WIDTH.with(|width| *width.borrow_mut() = Box::new(|_| 77.0));
    update();
    assert_eq!(width(), 77.0, "the next update measures the control again");
    assert!(!host.native_measurements_unsettled(), "settled again");
    assert_eq!(update(), 0, "settled again: an idle pass");

    // The same through AppKit's own layout and event loop: no retry for the native size alone.
    let drain = || {
        for _ in 0..5 {
            window.layoutIfNeeded();
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.02, false);
        }
    };
    script(Box::new(|read| 100.0 + read as f64));
    drain();
    assert_eq!(
        SCRIPTED_READS.get(),
        8,
        "an unstable size alone is not retried"
    );

    // Another element changes inside the last correction pass, while it presents the islands or
    // while its sizes are checked. That request gets its own follow-up update.
    for during_replay in [true, false] {
        let before = other_width();
        let change = {
            let other = other.clone();
            let text = if during_replay {
                "longer"
            } else {
                "longer still"
            };
            move || other.set_text(text)
        };
        if during_replay {
            script(Box::new(|read| 100.0 + read as f64));
            SCRIPTED_FRAME_HOOK.set(Some((7, Box::new(change))));
        } else {
            script(Box::new(move |read| {
                if read == 7 {
                    change();
                }
                100.0 + read as f64
            }));
        }
        drain();
        assert!(
            other_width() > before,
            "during_replay {during_replay}: the other element's update is lost"
        );
        assert_eq!(
            SCRIPTED_READS.get(),
            16,
            "during_replay {during_replay}: one follow-up update, then no retry"
        );
    }
    window.close();
    eprintln!(
        "native_peer_runtime: PASS one_update_checks_its_corrected_native_sizes (first update, provisional again, wrong guess, never settles in {reads} reads, another element's update during the last correction, idle passes query 0)"
    );
}

/// Issue #393 (PR #395 review): a control whose host is inactive (a deselected tab page) while the
/// window's backing scale changes is measured for the new scale once the page is shown again.
fn hidden_native_controls_follow_a_backing_scale_change() {
    use crate::host::TreeHost;
    use objc2::{DefinedClass, MainThreadOnly, define_class};
    use objc2_app_kit::{NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    define_class!(
        /// A window whose backing scale the test chooses, as if it moved between displays.
        #[unsafe(super(NSWindow))]
        #[thread_kind = objc2::MainThreadOnly]
        #[ivars = Cell<f64>]
        struct ScaledWindow;

        impl ScaledWindow {
            #[unsafe(method(backingScaleFactor))]
            fn backing_scale_factor(&self) -> f64 {
                self.ivars().get()
            }
        }
    );

    let this = ScaledWindow::alloc(crate::ffi::mtm()).set_ivars(Cell::new(2.0));
    let window: Retained<ScaledWindow> = unsafe {
        msg_send![
            super(this),
            initWithContentRect: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(640.0, 120.0)),
            styleMask: NSWindowStyleMask::Titled,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ]
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let button = Button::new();
    button.set_text("Display");
    let row = HorizontalLayout::new();
    row.children().add(button.clone() as Rc<dyn UIElementExt>);
    let view: Retained<NSView> = native(&button);
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    host.set_tree(row as Rc<dyn UIElementExt>);
    host.layoutSubtreeIfNeeded();
    let widths = || {
        view.layoutSubtreeIfNeeded();
        let core = button.measured_size().expect("the button is measured");
        (core.width as f64, view.fittingSize().width)
    };
    let before = widths();
    assert_eq!(before.0, before.1, "settled at 2x");
    // The sizes of one update, and the native reads of the unchanged pass after it.
    let update = |step: &str| {
        host.layout();
        let sizes = widths();
        assert_eq!(sizes.0, sizes.1, "{step}");
        crate::ffi::take_fitting_size_queries();
        host.layout();
        if std::env::var_os("ELWINDUI_LAYOUT_CACHE").is_none() {
            assert_eq!(
                crate::ffi::take_fitting_size_queries(),
                0,
                "{step}: native size queries of an idle pass"
            );
        }
        sizes
    };
    // Shown during the change.
    window.ivars().set(1.0);
    host.viewDidChangeBackingProperties();
    assert_ne!(update("shown, 2x to 1x"), before);
    window.ivars().set(2.0);
    host.viewDidChangeBackingProperties();
    assert_eq!(update("shown, back to 2x"), before);

    host.set_active(false);
    window.ivars().set(1.0);
    host.viewDidChangeBackingProperties();
    host.set_active(true);
    let after = update("settled at 1x after the page is shown again");
    assert_ne!(before.0, after.0, "the two scales give different sizes");
    window.close();
    eprintln!(
        "native_peer_runtime: PASS hidden_native_controls_follow_a_backing_scale_change ({} -> {})",
        before.0, after.0
    );
}

/// Issue #288 on a real host (Issue #316 I): a relayout that nothing asked for runs `layout_root`
/// without measuring or arranging any element. After one leaf was invalidated it measures that leaf
/// alone while the leaf keeps its DesiredSize, and the leaf with its ancestors when the size changes
/// (`layout_design.md` "Layout result reuse"); no sibling is measured in either case.
fn idle_relayout_measures_only_the_invalidated_path() {
    use crate::host::TreeHost;
    use objc2::{DefinedClass, MainThreadOnly};
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(crate::ffi::mtm()),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(480.0, 320.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    // root > outer > inner > deep, with sibling leaves at every level.
    let leaf = |text: &str| {
        let button = Button::new();
        button.set_text(text);
        button
    };
    let group = |children: Vec<Rc<dyn UIElementExt>>| {
        let layout = VerticalLayout::new();
        for child in children {
            layout.children().add(child);
        }
        layout as Rc<dyn UIElementExt>
    };
    let deep = leaf("deep");
    let inner = group(vec![leaf("inner sibling"), deep.clone()]);
    let outer = group(vec![leaf("outer sibling"), inner]);
    let root = group(vec![group(vec![leaf("a"), leaf("b")]), outer]);
    let host = TreeHost::new();
    window.setContentView(Some(&host));
    host.set_tree(root);
    host.layoutSubtreeIfNeeded();
    // The native sizes are settled before anything is counted.
    host.layout();
    let pass = || {
        host.layout();
        let counts = layout_override_counts();
        (counts.measure, counts.arrange)
    };
    let idle = pass();
    deep.invalidate_measure();
    let same_size = pass();
    deep.set_text("a much longer text than any sibling shows");
    let new_size = pass();
    let idle_again = pass();
    if std::env::var_os("ELWINDUI_LAYOUT_CACHE").is_none() {
        assert_eq!(idle, (0, 0), "nothing invalidated");
        assert_eq!(same_size, (1, 1), "the invalidated leaf only");
        assert_eq!(new_size.0, 4, "root, outer, inner and the leaf");
        assert_eq!(idle_again, (0, 0), "every result is valid again");
    }
    // A flush runs a pass only while one is pending. Every pass clears `follow_up_due`.
    host.layoutSubtreeIfNeeded();
    host.ivars().follow_up_due.set(true);
    deep.flush_interactive_relayout();
    assert!(host.ivars().follow_up_due.get(), "nothing to flush");
    deep.invalidate_arrange();
    deep.flush_interactive_relayout();
    assert!(!host.ivars().follow_up_due.get(), "the pending pass ran");
    assert!(deep.arranged_width().is_some());
    host.ivars().follow_up_due.set(true);
    deep.flush_interactive_relayout();
    assert!(host.ivars().follow_up_due.get(), "already flushed");
    // A new host size is pending work too, though nothing was invalidated.
    host.setFrameSize(NSSize::new(500.0, 320.0));
    deep.flush_interactive_relayout();
    assert!(!host.ivars().follow_up_due.get(), "the resized pass ran");
    window.close();
    eprintln!(
        "native_peer_runtime: PASS idle_relayout_measures_only_the_invalidated_path (measure, arrange: idle {idle:?}, leaf with the same size {same_size:?}, leaf with a new size {new_size:?}, idle {idle_again:?})"
    );
}

/// Issue #417: when a `ScrollView`'s root content has `margin > 0`, AppKit's `documentView`
/// (`TreeHost`) must size its unconstrained axis to `measured_size()` (including the root margin),
/// not `arranged_width()`/`arranged_height()`. Otherwise the trailing edge of the bottom/right
/// control protrudes past `content_host.frame` and `NSView::hitTest:` returns `nil`.
fn scroll_view_root_margin_included_in_content_host_frame_and_hit_test() {
    use objc2_app_kit::{NSButton, NSView};
    use objc2_foundation::NSPoint;

    let run_layout = |scroll_ns: &NSScrollView| {
        let ns_window = scroll_ns
            .window()
            .expect("the ScrollView is in the Window's view tree");
        for _ in 0..3 {
            if let Some(content) = ns_window.contentView() {
                content.setNeedsLayout(true);
                content.layoutSubtreeIfNeeded();
            }
            if let Some(document) = scroll_ns.documentView() {
                document.setNeedsLayout(true);
                document.layoutSubtreeIfNeeded();
            }
        }
    };

    let assert_hits_button = |document: &NSView,
                              button_ns: &NSButton,
                              probe_in_doc: NSPoint,
                              label: &str| {
        let superview = unsafe { document.superview() }
            .expect("documentView must have an enclosing NSClipView superview");
        let point_in_superview = superview.convertPoint_fromView(probe_in_doc, Some(document));
        let hit = document.hitTest(point_in_superview);
        let hit = hit.unwrap_or_else(|| {
            panic!(
                "{label}: documentView.hitTest({point_in_superview:?}) returned nil for doc point {probe_in_doc:?} (doc frame = {:?})",
                document.frame()
            )
        });
        let button_view: &NSView = button_ns;
        let matches = std::ptr::eq(Retained::as_ptr(&hit), button_view as *const NSView)
            || hit.isDescendantOf(button_view);
        assert!(
            matches,
            "{label}: expected hitTest at doc point {probe_in_doc:?} to hit button {button_view:?}, got {hit:?}"
        );
    };

    // Case 1: vertical ScrollView (default) with root margin 12.0.
    {
        let margin = 12.0_f32;
        let spacer = Rectangle::new();
        spacer.set_width(140.0);
        spacer.set_height(90.0);
        let bottom_button = Button::new();
        bottom_button.set_text("Bottom Action");
        bottom_button.set_width(140.0);
        bottom_button.set_height(32.0);

        let content_root = VerticalLayout::new();
        content_root.set_margin(margin);
        content_root.children().add(spacer as Rc<dyn UIElementExt>);
        content_root
            .children()
            .add(bottom_button.clone() as Rc<dyn UIElementExt>);

        let scroll = ScrollView::new();
        scroll.set_width(240.0);
        scroll.set_height(100.0);
        scroll.set_content(content_root.clone() as Rc<dyn UIElementExt>);

        let window = Window::new();
        window.set_width(320.0);
        window.set_height(200.0);
        window.set_content(scroll.clone() as Rc<dyn UIElementExt>);
        window.__window_peer();

        let scroll_ns: Retained<NSScrollView> = native(&scroll);
        run_layout(&scroll_ns);

        let document = scroll_ns
            .documentView()
            .expect("ScrollView has a documentView");
        let clip_view = scroll_ns.contentView();
        let arranged_h = content_root
            .arranged_height()
            .expect("content_root arranged_height");
        let measured_h = content_root
            .measured_size()
            .expect("content_root measured_size")
            .height;
        assert!(
            (measured_h - (arranged_h + 2.0 * margin)).abs() < 0.5,
            "vertical root measured_h ({measured_h}) should equal arranged_h ({arranged_h}) + 2*margin"
        );

        let doc_frame = document.frame();
        assert!(
            (doc_frame.size.height - measured_h as f64).abs() < 0.5,
            "vertical documentView frame height ({}) must match measured height ({measured_h}) including margins",
            doc_frame.size.height
        );
        assert!(
            (doc_frame.size.width - clip_view.bounds().size.width).abs() < 0.5,
            "constrained horizontal axis ({}) must keep clip view width ({})",
            doc_frame.size.width,
            clip_view.bounds().size.width
        );

        let button_ns: Retained<NSButton> = native(&bottom_button);
        let btn_in_doc = document.convertRect_fromView(button_ns.bounds(), Some(&button_ns));
        let btn_bottom = btn_in_doc.origin.y + btn_in_doc.size.height;
        let probe_y = arranged_h as f64 + (margin as f64 * 0.5);
        assert!(
            probe_y > arranged_h as f64 && probe_y < btn_bottom,
            "probe_y ({probe_y}) must lie beyond margin-excluded arranged_h ({arranged_h}) and inside bottom_button (..{btn_bottom})"
        );
        let probe_x = btn_in_doc.origin.x + btn_in_doc.size.width * 0.5;
        assert_hits_button(
            &document,
            &button_ns,
            NSPoint::new(probe_x, probe_y),
            "vertical ScrollView bottom-edge button",
        );

        window.close();
    }

    // Case 2: horizontal ScrollView (`horizontal_scroll_enabled: true`) with root margin 12.0.
    {
        let margin = 12.0_f32;
        let spacer = Rectangle::new();
        spacer.set_width(120.0);
        spacer.set_height(32.0);
        let right_button = Button::new();
        right_button.set_text("Right Action");
        right_button.set_width(110.0);
        right_button.set_height(32.0);

        let content_root = HorizontalLayout::new();
        content_root.set_margin(margin);
        content_root.children().add(spacer as Rc<dyn UIElementExt>);
        content_root
            .children()
            .add(right_button.clone() as Rc<dyn UIElementExt>);

        let scroll = ScrollView::new();
        scroll.set_width(160.0);
        scroll.set_height(90.0);
        scroll.set_horizontal_scroll_enabled(true);
        scroll.set_vertical_scroll_enabled(false);
        scroll.set_content(content_root.clone() as Rc<dyn UIElementExt>);

        let window = Window::new();
        window.set_width(320.0);
        window.set_height(200.0);
        window.set_content(scroll.clone() as Rc<dyn UIElementExt>);
        window.__window_peer();

        let scroll_ns: Retained<NSScrollView> = native(&scroll);
        run_layout(&scroll_ns);

        let document = scroll_ns
            .documentView()
            .expect("ScrollView has a documentView");
        let clip_view = scroll_ns.contentView();
        let arranged_w = content_root
            .arranged_width()
            .expect("content_root arranged_width");
        let measured_w = content_root
            .measured_size()
            .expect("content_root measured_size")
            .width;
        assert!(
            (measured_w - (arranged_w + 2.0 * margin)).abs() < 0.5,
            "horizontal root measured_w ({measured_w}) should equal arranged_w ({arranged_w}) + 2*margin"
        );

        let doc_frame = document.frame();
        assert!(
            (doc_frame.size.width - measured_w as f64).abs() < 0.5,
            "horizontal documentView frame width ({}) must match measured width ({measured_w}) including margins",
            doc_frame.size.width
        );
        assert!(
            (doc_frame.size.height - clip_view.bounds().size.height).abs() < 0.5,
            "constrained vertical axis ({}) must keep clip view height ({})",
            doc_frame.size.height,
            clip_view.bounds().size.height
        );

        let button_ns: Retained<NSButton> = native(&right_button);
        let btn_in_doc = document.convertRect_fromView(button_ns.bounds(), Some(&button_ns));
        let btn_right = btn_in_doc.origin.x + btn_in_doc.size.width;
        let probe_x = arranged_w as f64 + (margin as f64 * 0.5);
        assert!(
            probe_x > arranged_w as f64 && probe_x < btn_right,
            "probe_x ({probe_x}) must lie beyond margin-excluded arranged_w ({arranged_w}) and inside right_button (..{btn_right})"
        );
        let probe_y = btn_in_doc.origin.y + btn_in_doc.size.height * 0.5;
        assert_hits_button(
            &document,
            &button_ns,
            NSPoint::new(probe_x, probe_y),
            "horizontal ScrollView right-edge button",
        );

        window.close();
    }

    eprintln!(
        "native_peer_runtime: PASS scroll_view_root_margin_included_in_content_host_frame_and_hit_test"
    );
}

/// The nearest `TreeHost` above `view`.
fn enclosing_host(view: &objc2_app_kit::NSView) -> Retained<crate::host::TreeHost> {
    let mut current = unsafe { view.superview() };
    loop {
        let candidate = current.expect("the view sits under a TreeHost");
        match candidate.downcast::<crate::host::TreeHost>() {
            Ok(host) => return host,
            Err(candidate) => current = unsafe { candidate.superview() },
        }
    }
}

/// `before, TabView [page 0: text, pad, ScrollView [top, 400pt gap, bottom]; page 1: other], after`,
/// shown in a key window.
struct NestedTabStops {
    window: Rc<Window>,
    ns_window: Retained<objc2_app_kit::NSWindow>,
    before: Rc<VerticalLayout>,
    tabs: Rc<TabView>,
    text: Rc<TextBox>,
    pad: Rc<VerticalLayout>,
    scroll: Rc<ScrollView>,
    top: Rc<VerticalLayout>,
    bottom: Rc<TextBox>,
    other: Rc<TextBox>,
    after: Rc<VerticalLayout>,
}

impl NestedTabStops {
    fn new() -> Self {
        let pad = || {
            let pad = VerticalLayout::new();
            pad.set_tab_stop(true);
            pad.set_height(20.0);
            pad
        };
        let (before, page_pad, top, after) = (pad(), pad(), pad(), pad());
        let (text, bottom, other) = (TextBox::new(), TextBox::new(), TextBox::new());
        let gap = VerticalLayout::new();
        gap.set_height(400.0);
        let scrolled = VerticalLayout::new();
        scrolled.children().add(top.clone() as Rc<dyn UIElementExt>);
        scrolled.children().add(gap as Rc<dyn UIElementExt>);
        scrolled
            .children()
            .add(bottom.clone() as Rc<dyn UIElementExt>);
        let scroll = ScrollView::new();
        scroll.set_height(80.0);
        scroll.set_content(scrolled as Rc<dyn UIElementExt>);
        let page = VerticalLayout::new();
        page.children().add(text.clone() as Rc<dyn UIElementExt>);
        page.children()
            .add(page_pad.clone() as Rc<dyn UIElementExt>);
        page.children().add(scroll.clone() as Rc<dyn UIElementExt>);
        let other_page = VerticalLayout::new();
        other_page
            .children()
            .add(other.clone() as Rc<dyn UIElementExt>);
        let item = |header: &str, content: Rc<dyn UIElementExt>| {
            let item = TabViewItem::new();
            item.set_header(header);
            item.set_content(content);
            item
        };
        let tabs = TabView::new();
        tabs.set_height(260.0);
        tabs.set_children(vec![
            item("One", page as Rc<dyn UIElementExt>),
            item("Two", other_page as Rc<dyn UIElementExt>),
        ]);
        let root = VerticalLayout::new();
        root.children().add(before.clone() as Rc<dyn UIElementExt>);
        root.children().add(tabs.clone() as Rc<dyn UIElementExt>);
        root.children().add(after.clone() as Rc<dyn UIElementExt>);
        let window = Window::new();
        window.set_content(root as Rc<dyn UIElementExt>);
        window.__window_peer();
        let tabs_ns: Retained<objc2_app_kit::NSView> = native(&tabs);
        let ns_window = tabs_ns.window().expect("the TabView is in the Window");
        ns_window.makeKeyAndOrderFront(None);
        let this = Self {
            window,
            ns_window,
            before,
            tabs,
            text,
            pad: page_pad,
            scroll,
            top,
            bottom,
            other,
            after,
        };
        this.settle();
        this
    }

    fn settle(&self) {
        for _ in 0..3 {
            self.ns_window.layoutIfNeeded();
        }
    }

    fn stops(&self) -> Vec<(&'static str, Rc<dyn UIElementExt>)> {
        vec![
            ("before", self.before.clone() as Rc<dyn UIElementExt>),
            ("tabs", self.tabs.clone() as Rc<dyn UIElementExt>),
            ("text", self.text.clone() as Rc<dyn UIElementExt>),
            ("pad", self.pad.clone() as Rc<dyn UIElementExt>),
            ("top", self.top.clone() as Rc<dyn UIElementExt>),
            ("bottom", self.bottom.clone() as Rc<dyn UIElementExt>),
            ("other", self.other.clone() as Rc<dyn UIElementExt>),
            ("after", self.after.clone() as Rc<dyn UIElementExt>),
        ]
    }

    /// The names of every element that reports focus.
    fn focused(&self) -> Vec<&'static str> {
        self.stops()
            .iter()
            .filter(|(_, stop)| stop.focus_state() != elwindui_core::input::FocusState::Unfocused)
            .map(|(name, _)| *name)
            .collect()
    }

    fn send(&self, code: u16, chars: &str, flags: objc2_app_kit::NSEventModifierFlags) {
        let chars = NSString::from_str(chars);
        self.ns_window.sendEvent(
            &objc2_app_kit::NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                objc2_app_kit::NSEventType::KeyDown,
                objc2_foundation::NSPoint::new(0.0, 0.0),
                flags,
                0.0,
                self.ns_window.windowNumber(),
                None,
                &chars,
                &chars,
                false,
                code,
            )
            .expect("synthetic key event"),
        );
    }

    fn tab(&self, shift: bool) {
        use objc2_app_kit::NSEventModifierFlags as Flags;
        if shift {
            self.send(48, "\u{19}", Flags::Shift);
        } else {
            self.send(48, "\t", Flags::empty());
        }
    }

    fn first_responder_is_in(&self, view: &objc2_app_kit::NSView) -> bool {
        self.ns_window
            .firstResponder()
            .and_then(|responder| responder.downcast::<objc2_app_kit::NSView>().ok())
            .is_some_and(|responder| responder.isDescendantOf(view))
    }

    /// Asserts that only `name` has focus, and that keys arrive there: a text field's own view is
    /// first responder, or the host of a self-drawn element.
    fn assert_focus(&self, name: &str, step: &str) {
        assert_eq!(self.focused(), [name], "{step}: the only focused element");
        let field = |field: &Rc<TextBox>| native::<_, objc2_app_kit::NSView>(field);
        let host_of = |view: &objc2_app_kit::NSView| {
            Retained::into_super(enclosing_host(view)) as Retained<objc2_app_kit::NSView>
        };
        let tabs: Retained<objc2_app_kit::NSView> = native(&self.tabs);
        let is_first_responder = |host: Retained<objc2_app_kit::NSView>| {
            self.ns_window.firstResponder().is_some_and(|responder| {
                std::ptr::eq(
                    Retained::as_ptr(&responder).cast::<()>(),
                    Retained::as_ptr(&host).cast::<()>(),
                )
            })
        };
        let follows = match name {
            "text" => self.first_responder_is_in(&field(&self.text)),
            "bottom" => self.first_responder_is_in(&field(&self.bottom)),
            "other" => self.first_responder_is_in(&field(&self.other)),
            "pad" => is_first_responder(host_of(&field(&self.text))),
            "top" => is_first_responder(host_of(&field(&self.bottom))),
            // AppKit refuses the native tab view without keyboard navigation; its host takes over.
            "tabs" => is_first_responder(tabs.clone()) || is_first_responder(host_of(&tabs)),
            _ => is_first_responder(host_of(&tabs)),
        };
        assert!(follows, "{step}: the first responder follows to {name}");
    }

    /// `(visible top, visible height, document height)` of the ScrollView.
    fn scroll_position(&self) -> (f64, f64, f64) {
        let scroll: Retained<NSScrollView> = native(&self.scroll);
        let visible = scroll.contentView().bounds();
        let document = scroll.documentView().expect("document view").frame();
        (visible.origin.y, visible.size.height, document.size.height)
    }
}

/// Issue #342: Tab and Shift+Tab run through the selected `TabView` page and the `ScrollView`
/// inside it as one order. The first responder follows into and out of each nested host, typed
/// text lands in the field just reached, each move is one lost and one got, and a stop scrolled
/// out of view is scrolled in.
fn tab_crosses_nested_hosts() {
    use objc2_app_kit::NSEventModifierFlags as Flags;

    let n = NestedTabStops::new();
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    for (name, stop) in n.stops() {
        for event in ["on_got_focus", "on_lost_focus"] {
            let log = Rc::clone(&log);
            register_routed_handler::<()>(
                &stop.as_ui_element().routed_handlers,
                event,
                Box::new(move |_, _| log.borrow_mut().push(format!("{name} {event}"))),
            );
        }
    }
    let order = ["before", "tabs", "text", "pad", "top", "bottom", "after"];
    assert!(n.before.focus());
    n.assert_focus("before", "start");
    for shift in [false, true] {
        let mut previous = "before";
        for step in 1..=order.len() {
            let index = if shift {
                order.len() - step
            } else {
                step % order.len()
            };
            let name = order[index];
            log.borrow_mut().clear();
            n.tab(shift);
            let step = format!("Tab (shift={shift}) from {previous}");
            n.assert_focus(name, &step);
            assert_eq!(
                *log.borrow(),
                [
                    format!("{previous} on_lost_focus"),
                    format!("{name} on_got_focus")
                ],
                "{step}: one lost, then one got"
            );
            let (top, height, document) = n.scroll_position();
            match name {
                "bottom" => assert!(
                    top > 0.0 && (top + height - document).abs() < 1.0,
                    "{step}: the bottom stop is scrolled into view ({top}+{height}/{document})"
                ),
                "top" => assert!(top.abs() < 1.0, "{step}: the top stop is in view ({top})"),
                _ => {}
            }
            previous = name;
        }
    }
    for (field, name) in [(&n.text, "text"), (&n.bottom, "bottom")] {
        assert!(field.focus(), "focus() on {name}, in another host");
        n.assert_focus(name, "focus()");
        n.send(7, "x", Flags::empty());
        let native: Retained<objc2_app_kit::NSTextField> = native(field);
        assert_eq!(native.stringValue().to_string(), "x", "typed into {name}");
    }

    // `focus()` does not scroll, and Tab to a stop already in view does not either.
    let scroll: Retained<NSScrollView> = native(&n.scroll);
    scroll
        .contentView()
        .scrollToPoint(objc2_foundation::NSPoint::new(0.0, 5.0));
    assert!(n.pad.focus());
    assert_eq!(n.scroll_position().0, 5.0, "focus() leaves the position");
    n.tab(false);
    n.assert_focus("top", "Tab from pad");
    assert_eq!(
        n.scroll_position().0,
        0.0,
        "the partly hidden stop is shown"
    );
    scroll
        .contentView()
        .scrollToPoint(objc2_foundation::NSPoint::new(0.0, 0.0));
    n.tab(true);
    n.tab(false);
    assert_eq!(n.scroll_position().0, 0.0, "a visible stop does not scroll");
    n.window.close();
    eprintln!(
        "native_peer_runtime: PASS tab_crosses_nested_hosts ({} both ways, first responder follows, one lost/got per move, scrolled into view)",
        order.join(" -> ")
    );
}

/// Issue #342: hiding the page that holds focus moves focus to the `TabView`, and the next Tab
/// enters the page now shown. No first responder stays in the hidden page.
fn hiding_the_focused_page_moves_focus_to_the_tab_view() {
    for user in [false, true] {
        // In the page itself, then in the ScrollView nested in it; native and self-drawn.
        for from in ["text", "pad", "bottom", "top"] {
            let n = NestedTabStops::new();
            let label = format!("user={user} from={from}");
            let page_host = enclosing_host(&native::<_, objc2_app_kit::NSView>(&n.text));
            let stops = n.stops();
            let (_, stop) = stops.iter().find(|(name, _)| *name == from).unwrap();
            assert!(stop.focus());
            n.assert_focus(from, &label);
            if user {
                n.tabs
                    .__tab_view_peer()
                    .as_any()
                    .downcast_ref::<AppKitTabViewPeer>()
                    .expect("AppKit TabView peer")
                    .regression_user_select(1);
            } else {
                n.tabs.set_selected_index(1);
            }
            n.settle();
            n.assert_focus("tabs", &label);
            assert!(!n.first_responder_is_in(&page_host), "{label}");
            assert!(!stop.focus(), "{label}: a hidden page refuses focus()");
            n.assert_focus("tabs", &label);
            n.tab(false);
            n.assert_focus("other", &label);
            n.tab(false);
            n.assert_focus("after", &label);
            n.window.close();
        }
    }
    // A TabView that takes no focus: focus is released, and keys still reach the outer host. The
    // same holds for a removed page.
    for remove in [false, true] {
        for from in ["text", "pad", "bottom", "top"] {
            let n = NestedTabStops::new();
            let label = format!("remove={remove} from={from}");
            let stops = n.stops();
            let (_, stop) = stops.iter().find(|(name, _)| *name == from).unwrap();
            n.tabs.set_tab_stop(false);
            assert!(stop.focus());
            if remove {
                ListExt::remove_at(&*n.tabs, 0);
            } else {
                n.tabs.set_selected_index(1);
            }
            n.settle();
            assert!(n.focused().is_empty(), "{label}: released");
            n.tab(false);
            n.assert_focus("before", &label);
            n.window.close();
        }
    }
    eprintln!(
        "native_peer_runtime: PASS hiding_the_focused_page (focus to TabView, then the new page)"
    );
}

/// A click hides the page that has focus, and its `on_lost_focus` selects another tab, or the old
/// one again: that choice wins. A handler that adds or removes another tab keeps the clicked one.
/// The shown tab, the shown page, Core and the accessibility tree agree, whether the tab is clicked
/// or selected through accessibility.
fn selection_made_by_a_lost_handler_wins() {
    for by_click in [false, true] {
        for (change, shown, index) in [
            ("other", "Three", 2),
            ("same", "One", 0),
            ("remove", "Two", 0),
            ("add", "Two", 1),
        ] {
            let n = NestedTabStops::new();
            let third = TabViewItem::new();
            third.set_header("Three");
            third.set_content(VerticalLayout::new() as Rc<dyn UIElementExt>);
            ListExt::add(&*n.tabs, third as Rc<dyn TabViewItemExt>);
            n.settle();
            let reported = Rc::new(RefCell::new(Vec::new()));
            let sink = Rc::clone(&reported);
            n.tabs
                .set_on_select(Box::new(move |index| sink.borrow_mut().push(index)));
            assert!(n.text.focus());
            let weak = Rc::downgrade(&n.tabs);
            n.text.register_routed_handler::<()>(
                "on_lost_focus",
                Box::new(move |_, _| {
                    let tabs = weak.upgrade().expect("the TabView is alive");
                    match change {
                        "other" => tabs.set_selected_index(2),
                        "same" => tabs.set_selected_index(0),
                        "add" => {
                            let last = TabViewItem::new();
                            last.set_header("Four");
                            ListExt::add(&*tabs, last as Rc<dyn TabViewItemExt>);
                        }
                        _ => {
                            ListExt::remove_at(&*tabs, 0);
                        }
                    }
                }),
            );
            let peer = n.tabs.__tab_view_peer();
            let peer = peer
                .as_any()
                .downcast_ref::<AppKitTabViewPeer>()
                .expect("AppKit TabView peer");
            if by_click {
                peer.regression_user_select(1);
            } else {
                let id = n.tabs.__accessibility_owned_nodes()[1].id;
                n.tabs.__perform_owned_accessibility_action(
                    id,
                    elwindui_core::accessibility::AccessibilityAction::Select,
                );
            }
            n.settle();
            let label = format!("click={by_click} change={change}");
            let (rows, selected) = peer.regression_snapshot();
            let pages: Vec<&str> = rows
                .iter()
                .filter(|row| row.2)
                .map(|row| row.0.as_str())
                .collect();
            assert_eq!(pages, [shown], "{label}: page");
            assert_eq!(selected, Some(index), "{label}: native");
            assert_eq!(n.tabs.selected_index(), index, "{label}: Core");
            let semantic: Vec<String> = n
                .tabs
                .__accessibility_owned_nodes()
                .into_iter()
                .filter(|tab| tab.semantics.state.selected == Some(true))
                .filter_map(|tab| tab.semantics.label)
                .collect();
            assert_eq!(semantic, [shown], "{label}: accessibility");
            // Only a selection that still stands is reported, once.
            let expected: &[usize] = if change == "add" { &[1] } else { &[] };
            assert_eq!(*reported.borrow(), expected, "{label}: reported");
            n.window.close();
        }
    }
    eprintln!(
        "native_peer_runtime: PASS selection_made_by_a_lost_handler_wins (click and accessibility; other tab, old tab, tab removed or added)"
    );
}

/// Issue #342: AppKit refuses a native control reached by Tab, as it does for most controls when
/// keyboard navigation is off. The control's own host takes first responder, so the next Tab goes
/// on from it instead of from where focus came.
fn tab_onto_a_refusing_control_keeps_keys_in_its_host() {
    let n = NestedTabStops::new();
    let refusing: Retained<NSControl> = native(&n.text);
    refusing.setRefusesFirstResponder(true);
    assert!(!refusing.acceptsFirstResponder());
    assert!(n.tabs.focus());
    n.tab(false);
    assert_eq!(n.focused(), ["text"], "Core focus reaches the control");
    let host = enclosing_host(&refusing);
    assert!(n.ns_window.firstResponder().is_some_and(|responder| {
        std::ptr::eq(
            Retained::as_ptr(&responder).cast::<()>(),
            Retained::as_ptr(&host).cast::<()>(),
        )
    }));
    n.tab(false);
    n.assert_focus("pad", "Tab from the refusing control");
    n.tab(true);
    n.tab(true);
    n.assert_focus("tabs", "Shift+Tab over the refusing control");
    n.window.close();
    eprintln!(
        "native_peer_runtime: PASS refusing_control (its host is first responder, Tab goes on)"
    );
}

/// Issue #342: an `on_lost_focus` handler that moves focus on wins over the move that fired it, and
/// the first responder ends where Core focus does. By `focus()` and by Tab, onto a self-drawn
/// element and onto a native control.
fn focus_moved_by_a_lost_handler_wins_natively() {
    for by_tab in [false, true] {
        for to_native in [false, true] {
            let n = NestedTabStops::new();
            let (winner, name): (Rc<dyn UIElementExt>, _) = if to_native {
                (n.bottom.clone(), "bottom")
            } else {
                (n.pad.clone(), "pad")
            };
            assert!(n.text.focus());
            n.text.register_routed_handler::<()>(
                "on_lost_focus",
                Box::new(move |_, _| {
                    winner.focus();
                }),
            );
            let label = format!("tab={by_tab} native={to_native}");
            if by_tab {
                // Backward, so the move itself heads for the TabView.
                n.tab(true);
            } else {
                assert!(!n.after.focus(), "{label}: the older request loses");
            }
            n.assert_focus(name, &label);
            n.window.close();
        }
    }
    eprintln!(
        "native_peer_runtime: PASS lost_handler_wins (focus() and Tab, self-drawn and native)"
    );
}

/// Issue #342: a text field that takes focus back once when it loses it (validation) keeps it: the
/// request that made it lose focus reports failure, and typed text still lands in the field.
fn focus_taken_back_by_the_losing_field_stays_there() {
    use objc2_app_kit::NSEventModifierFlags as Flags;

    for to in ["other field", "self-drawn", "same host"] {
        let n = NestedTabStops::new();
        assert!(n.text.focus());
        let (losses, field) = (Rc::new(Cell::new(0)), Rc::downgrade(&n.text));
        let count = Rc::clone(&losses);
        n.text.register_routed_handler::<()>(
            "on_lost_focus",
            Box::new(move |_, _| {
                count.set(count.get() + 1);
                if count.get() == 1 {
                    field.upgrade().expect("the field is alive").focus();
                }
            }),
        );
        let moved = match to {
            "other field" => n.bottom.focus(),
            "self-drawn" => n.after.focus(),
            _ => n.pad.focus(),
        };
        assert!(!moved, "{to}: the older request loses");
        n.assert_focus("text", to);
        assert_eq!(losses.get(), 1, "{to}: lost once");
        n.send(7, "x", Flags::empty());
        let native: Retained<objc2_app_kit::NSTextField> = native(&n.text);
        assert_eq!(native.stringValue().to_string(), "x", "{to}: typed into it");
        n.window.close();
    }
    eprintln!("native_peer_runtime: PASS focus_taken_back (the losing field keeps focus and keys)");
}

/// Issue #342: collapsing a `ScrollView` whose content has focus releases that focus with the next
/// key, which the enclosing host receives.
fn collapsing_a_scroll_view_releases_focus_in_it() {
    for from in ["top", "bottom"] {
        let n = NestedTabStops::new();
        if from == "top" {
            assert!(n.top.focus());
        } else {
            assert!(n.bottom.focus());
        }
        n.scroll
            .set_visibility(elwindui_core::layout::Visibility::Collapsed);
        n.settle();
        n.tab(false);
        n.assert_focus("text", from);
        n.window.close();
    }
    eprintln!("native_peer_runtime: PASS collapsing_a_scroll_view (its focus is released)");
}

/// Issue #454: a press on nothing focusable in the outer host leaves focus on a self-drawn element
/// of a nested host, and that element still receives keys. A focused text field ends editing, as it
/// does after such a press in its own host, and a press on a focusable element moves focus there.
fn press_on_blank_space_keeps_keys_with_nested_focus() {
    use objc2_app_kit::NSEventModifierFlags as Flags;

    for from in ["pad", "top", "text", "hidden"] {
        for button in [
            objc2_app_kit::NSEventType::LeftMouseDown,
            objc2_app_kit::NSEventType::RightMouseDown,
        ] {
            let n = NestedTabStops::new();
            let label = format!("from={from} button={}", button.0);
            let stops = n.stops();
            // "hidden": `top`, in a ScrollView collapsed before the press.
            let start = if from == "hidden" { "top" } else { from };
            let (_, stop) = stops.iter().find(|(name, _)| *name == start).unwrap();
            let keys = Rc::new(Cell::new(0));
            let count = Rc::clone(&keys);
            register_routed_handler::<elwindui_core::input::KeyEventArgs>(
                &stop.as_ui_element().routed_handlers,
                "on_key_down",
                Box::new(move |_, _| count.set(count.get() + 1)),
            );
            assert!(stop.focus());
            let tabs: Retained<objc2_app_kit::NSView> = native(&n.tabs);
            let outer = enclosing_host(&tabs);
            if from == "hidden" {
                n.scroll
                    .set_visibility(elwindui_core::layout::Visibility::Collapsed);
                n.settle();
            }
            let press = |y: f64| {
                let point =
                    outer.convertPoint_toView(objc2_foundation::NSPoint::new(100.0, y), None);
                let event = objc2_app_kit::NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    button, point, Flags::empty(), 0.0, n.ns_window.windowNumber(), None, 0, 1, 1.0,
                )
                .expect("synthetic mouse event");
                // Through the window: it makes the pressed view first responder before `mouseDown:`.
                n.ns_window.sendEvent(&event);
            };
            // Below the 300pt of content, clear of the window's resize edge.
            press(outer.bounds().size.height - 30.0);
            if from == "text" {
                // AppKit reports a loss through the window on a later main-queue turn. How soon that
                // turn comes depends on what else the queue holds.
                let start = std::time::Instant::now();
                while !n.focused().is_empty() && start.elapsed().as_secs() < 5 {
                    objc2_core_foundation::CFRunLoop::run_in_mode(
                        unsafe { objc2_core_foundation::kCFRunLoopDefaultMode },
                        0.05,
                        false,
                    );
                }
                assert!(n.focused().is_empty(), "{label}: editing ended");
            } else if from == "hidden" {
                assert!(n.focused().is_empty(), "{label}: released");
                assert!(
                    !n.first_responder_is_in(&enclosing_host(&native::<_, objc2_app_kit::NSView>(
                        &n.bottom
                    ))),
                    "{label}: keys do not go to the hidden host"
                );
            } else {
                n.assert_focus(from, &label);
                n.send(7, "x", Flags::empty());
                assert_eq!(keys.get(), 1, "{label}: the key arrives");
            }
            // A panel is hit only where it paints.
            LayoutExt::set_background(
                &*n.before,
                Some(elwindui_core::graphics::Brush::Solid(
                    elwindui_core::graphics::Color::rgba(0, 0, 0, 255),
                )),
            );
            n.settle();
            press(5.0);
            n.assert_focus("before", &label);
            n.window.close();
        }
    }
    eprintln!("native_peer_runtime: PASS press_on_blank_space (nested focus keeps its keys)");
}

/// Issue #342: replaced `ScrollView` content and a removed `TabView` page leave the tab order at
/// once, also when they hold focus, and what replaces them joins it.
fn replaced_and_removed_content_leaves_the_tab_order() {
    let n = NestedTabStops::new();
    assert!(n.top.focus());
    let replacement = VerticalLayout::new();
    replacement.set_tab_stop(true);
    replacement.set_height(20.0);
    let content = VerticalLayout::new();
    content
        .children()
        .add(replacement.clone() as Rc<dyn UIElementExt>);
    n.scroll.set_content(content as Rc<dyn UIElementExt>);
    n.settle();
    assert!(n.focused().is_empty(), "the replaced content lost focus");
    assert!(n.pad.focus());
    n.tab(false);
    assert!(n.focused().is_empty(), "only the replacement has focus");
    assert_eq!(
        replacement.focus_state(),
        elwindui_core::input::FocusState::Keyboard
    );
    n.tab(false);
    n.assert_focus("after", "Tab from the replacement");

    assert!(n.text.focus());
    ListExt::remove_at(&*n.tabs, 0);
    n.settle();
    assert!(
        !n.focused().contains(&"text"),
        "the removed page lost focus"
    );
    assert!(n.tabs.focus());
    n.tab(false);
    n.assert_focus("other", "Tab into the page left");
    n.tab(false);
    n.assert_focus("after", "Tab out of it");
    n.window.close();
    eprintln!(
        "native_peer_runtime: PASS replaced_and_removed_content (old content left the order)"
    );
}
