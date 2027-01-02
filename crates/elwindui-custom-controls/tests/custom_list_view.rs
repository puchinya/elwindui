//! Issue #416: `CustomListView` used as an application uses it, from another crate's `view!`.
//!
//! - A `for` region's rows are built on demand and discarded (unmounted, subscriptions released)
//!   when they leave the realized range, whatever brought the change: scrolling, a far jump,
//!   replaced items or an unbounded height.
//! - Selection, keyboard, pointer, wheel and scrollbar input, and following of `Rc` items.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use elwindui::core::accessibility::{AccessibilityAction, AccessibilityRole};
use elwindui::core::base::{Point, Size};
use elwindui::core::focus::{FocusDirection, FocusTracker};
use elwindui::core::input::*;
use elwindui::core::ui::{
    FocusHost, PointerGestureHost, TextBlock, UIElementExt, layout_root, unmount_subtree,
};
use elwindui_custom_controls::{CustomListView, CustomListViewExt, ListSelectionMode};

thread_local! {
    static BUILT: Cell<usize> = const { Cell::new(0) };
    static LIVE: Cell<isize> = const { Cell::new(0) };
}

#[elwindui::viewmodel]
mod plugin_model {
    pub struct Plugin {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = 24.0)]
        height: f32,
    }
}

#[elwindui::viewmodel]
mod library_model {
    pub struct Library {
        #[observable(default = Vec::new())]
        plugins: Vec<std::rc::Rc<crate::Plugin>>,
        #[observable(default = None)]
        selected: Option<usize>,
    }
}

/// A row that counts how many exist.
#[elwindui::component(inherits VerticalLayout)]
struct PluginRow {
    #[prop(default = String::new())]
    name: String,
    #[prop(default = 24.0)]
    row_height: f32,
    body: view! {
        on_mount {
            BUILT.with(|count| count.set(count.get() + 1));
            LIVE.with(|count| count.set(count.get() + 1));
        }
        on_unmount {
            LIVE.with(|count| count.set(count.get() - 1));
        }
        height: row_height
        TextBlock { text: name }
    },
}

#[elwindui::component]
impl PluginRow {}

#[elwindui::component(inherits VerticalLayout)]
struct PluginList {
    #[bindable]
    library: Rc<Library>,
    #[prop(default = false)]
    show_notice: bool,
    #[state(default = Vec::new())]
    log: Vec<String>,
    body: view! {
        let list = elwindui_custom_controls::CustomListView {
            selected_index <=> library.selected
            on_item_click: |index| { this.note(format!("click {index}")); }
            on_selection_changed: |index| { this.note(format!("select {index:?}")); }
            PluginRow { name: "header" }
            if show_notice {
                PluginRow { name: "notice" }
            }
            for plugin in library.plugins {
                PluginRow {
                    name: plugin.name
                    row_height: plugin.height
                }
            }
            PluginRow { name: "footer" }
        };
        list
    },
}

#[elwindui::component]
impl PluginList {}

impl PluginList {
    fn note(&self, entry: String) {
        let mut log = self.log();
        log.push(entry);
        self.set_log(log);
    }
}

/// Items without `Rc` identity, two elements per item, and a row's own event handler.
#[elwindui::component(inherits VerticalLayout)]
struct NameList {
    #[prop(default = Vec::new())]
    names: Vec<String>,
    #[state(default = 0)]
    taps: usize,
    body: view! {
        let list = elwindui_custom_controls::CustomListView {
            item_height: 20.0
            show_separators: false
            for name in names {
                TextBlock {
                    text: format!("item-{name}")
                    on_tapped: |_event| { taps += 1; }
                }
                TextBlock { text: name }
            }
        };
        list
    },
}

#[elwindui::component]
impl NameList {}

/// A focusable control, as a button in a row is.
#[elwindui::component(inherits VerticalLayout)]
struct Stop {
    #[prop(default = String::new())]
    name: String,
    body: view! {
        tab_stop: true
        height: 20.0
        TextBlock { text: name }
    },
}

#[elwindui::component]
impl Stop {}

/// Focusable rows between two other focusable controls.
#[elwindui::component(inherits VerticalLayout)]
struct StopPage {
    #[prop(default = Vec::new())]
    names: Vec<String>,
    body: view! {
        Stop { name: "before" }
        elwindui_custom_controls::CustomListView {
            height: 100.0
            Stop { name: "fixed" }
            for name in names {
                Stop { name: name }
            }
        }
        Stop { name: "after" }
    },
}

#[elwindui::component]
impl StopPage {}

/// The same `for` in a ControlTemplate.
#[elwindui::component(inherits Control)]
struct TemplatedList {
    #[prop(default = Vec::new())]
    plugins: Vec<Rc<Plugin>>,
    template: template_view!(|this: Self| {
        elwindui_custom_controls::CustomListView {
            for plugin in this.plugins {
                PluginRow { name: plugin.name }
            }
        }
    }),
}

#[elwindui::component]
impl TemplatedList {}

/// A list nested in another `for`'s item, whose own `for` reads that item.
#[elwindui::component(inherits VerticalLayout)]
struct GroupedLists {
    #[prop(default = Vec::new())]
    groups: Vec<Rc<Library>>,
    body: view! {
        for group in groups {
            VerticalLayout {
                height: 60.0
                elwindui_custom_controls::CustomListView {
                    for plugin in group.plugins {
                        PluginRow { name: plugin.name }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl GroupedLists {}

struct TestFocus(FocusTracker);

impl FocusHost for TestFocus {
    fn request_focus(&self, target: &Rc<dyn UIElementExt>) -> bool {
        self.0.set_focus(target, FocusState::Programmatic)
    }
    fn clear_focus_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool {
        self.0.clear_focus_in_subtree(subtree)
    }
}

struct TestGestures(Rc<PointerDispatcher>);

impl PointerGestureHost for TestGestures {
    fn cancel_pointer_gesture_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool {
        self.0.cancel_for_subtree(subtree)
    }
}

struct Host {
    root: Rc<dyn UIElementExt>,
    list: Rc<CustomListView>,
    size: Size,
    pointer: Rc<PointerDispatcher>,
    focus: Rc<TestFocus>,
    time: Cell<f64>,
}

impl Host {
    fn new(root: Rc<dyn UIElementExt>, height: f32) -> Self {
        let list = find_list(&root).expect("the tree has a list");
        let root: Rc<dyn UIElementExt> = list.clone();
        let focus = Rc::new(TestFocus(FocusTracker::new()));
        root.set_focus_host(Some(focus.clone()));
        let pointer = Rc::new(PointerDispatcher::new());
        root.set_pointer_gesture_host(Some(Rc::new(TestGestures(pointer.clone()))));
        let host = Self {
            root,
            list,
            size: Size {
                width: 200.0,
                height,
            },
            pointer,
            focus,
            time: Cell::new(0.0),
        };
        host.layout();
        host
    }

    fn layout(&self) {
        layout_root(&self.root, self.size);
    }

    fn texts(&self) -> Vec<String> {
        let mut out = Vec::new();
        subtree_texts(&self.root, &mut out);
        out
    }

    fn send(&self, kind: RawPointerEventKind, x: f32, y: f32) -> bool {
        // A host lays out before it takes the next input.
        self.layout();
        self.time.set(self.time.get() + 1000.0);
        let handled = self.pointer.handle(
            &self.root,
            &self.focus.0,
            RawPointerEvent {
                kind,
                position: Point { x, y },
                screen_position: None,
                modifiers: KeyModifiers::default(),
                timestamp_ms: self.time.get(),
            },
        );
        self.layout();
        handled
    }

    fn tap(&self, y: f32) {
        self.send(RawPointerEventKind::Pressed(MouseButton::Left), 30.0, y);
        self.send(RawPointerEventKind::Released(MouseButton::Left), 30.0, y);
    }

    fn wheel(&self, delta_y: f32) -> bool {
        self.send(
            RawPointerEventKind::WheelChanged {
                delta_x: 0.0,
                delta_y,
            },
            30.0,
            30.0,
        )
    }

    fn key(&self, key: Key) -> bool {
        let routed = RoutedEventArgs::default();
        elwindui::core::ui::dispatch_routed(
            &self.root,
            "on_key_down",
            &KeyEventArgs {
                key,
                modifiers: KeyModifiers::default(),
                is_repeat: false,
            },
            &routed,
        );
        self.layout();
        routed.handled.get()
    }

    /// Visible text blocks as (text, top edge).
    fn visible(&self) -> Vec<(String, f32)> {
        let mut out = Vec::new();
        visible_texts(&self.root, 0.0, self.size.height, &mut out);
        out
    }

    fn shows(&self, text: &str) -> bool {
        self.visible().iter().any(|(shown, _)| shown == text)
    }
}

fn find_list(node: &Rc<dyn UIElementExt>) -> Option<Rc<CustomListView>> {
    if node.as_any().is::<CustomListView>() {
        let raw = Rc::into_raw(node.clone()) as *const CustomListView;
        // SAFETY: the concrete type was checked above and `raw` came from `Rc::into_raw`.
        return Some(unsafe { Rc::from_raw(raw) });
    }
    if node.visual_children().is_empty() {
        layout_root(
            node,
            Size {
                width: 200.0,
                height: 100.0,
            },
        );
    }
    node.visual_children().iter().find_map(find_list)
}

fn subtree_texts(node: &Rc<dyn UIElementExt>, out: &mut Vec<String>) {
    if let Some(text) = node.as_any().downcast_ref::<TextBlock>() {
        out.push(text.text.borrow().clone());
    }
    for child in node.visual_children() {
        subtree_texts(&child, out);
    }
}

fn visible_texts(node: &Rc<dyn UIElementExt>, y: f32, height: f32, out: &mut Vec<(String, f32)>) {
    let y = y + node.arranged_offset().map_or(0.0, |offset| offset.y);
    if let Some(text) = node.as_any().downcast_ref::<TextBlock>()
        && y >= 0.0
        && y < height
    {
        out.push((text.text.borrow().clone(), y));
    }
    for child in node.visual_children() {
        visible_texts(&child, y, height, out);
    }
}

fn plugin(name: impl Into<String>) -> Rc<Plugin> {
    let plugin = Plugin::new();
    plugin.set_name(name.into());
    plugin
}

fn plugins(count: usize) -> Vec<Rc<Plugin>> {
    (0..count)
        .map(|index| plugin(format!("p{index}")))
        .collect()
}

fn reset_counts() {
    BUILT.with(|count| count.set(0));
    LIVE.with(|count| count.set(0));
}

fn built() -> usize {
    BUILT.with(Cell::get)
}

fn live() -> isize {
    LIVE.with(Cell::get)
}

/// A 200-tall list of 40-tall rows (24 plus padding) shows at most 6 rows, plus 4 on each side.
/// The fixed header and footer stay mounted (the application owns them) wherever they are.
const VIEWPORT: f32 = 200.0;
const MAX_ROWS: isize = 14 + 2;

fn plugin_list(count: usize) -> (Rc<PluginList>, Rc<Library>, Host) {
    reset_counts();
    let library = Library::new();
    library.set_plugins(plugins(count));
    let view = PluginList::new(library.clone());
    let host = Host::new(view.clone(), VIEWPORT);
    view.set_log(Vec::new());
    (view, library, host)
}

fn take_log(view: &PluginList) -> Vec<String> {
    let log = view.log();
    view.set_log(Vec::new());
    log
}

#[test]
fn a_thousand_items_build_only_the_rows_around_the_viewport() {
    let (_view, library, host) = plugin_list(1_000);
    assert!(host.shows("header") && host.shows("p0") && host.shows("p3"));
    assert!(!host.texts().contains(&"p20".to_string()));
    let first = built();
    assert!(first <= 11, "initial layout built {first} rows");
    assert!(live() <= MAX_ROWS);

    // Scrolling builds each new row once and discards the ones left behind.
    for _ in 0..50 {
        host.wheel(-40.0);
        assert!(live() <= MAX_ROWS, "{} rows are alive", live());
    }
    assert!(built() <= first + 60, "{} rows built", built());
    assert!(!host.texts().contains(&"p0".to_string()));

    // A far jump builds only what it shows.
    let before = built();
    host.list.scroll_to_index(900);
    host.layout();
    assert!(host.shows("p899"));
    assert!(
        built() - before <= MAX_ROWS as usize,
        "{}",
        built() - before
    );
    assert!(live() <= MAX_ROWS, "{} rows are alive", live());

    // Replaced items.
    let before = built();
    library.set_plugins(plugins(2_000));
    host.layout();
    assert!(built() - before <= MAX_ROWS as usize);
    assert!(live() <= MAX_ROWS);

    // Fewer items than the scroll position: the list ends at the last row.
    library.set_plugins(plugins(10));
    host.layout();
    assert!(host.shows("footer") && host.shows("p9"));
    let (_, footer) = host.visible().pop().expect("rows are visible");
    assert_eq!(
        footer + 24.0 + 8.0,
        VIEWPORT,
        "aligned with the bottom edge"
    );
}

#[test]
fn an_unbounded_height_asks_for_ten_rows() {
    reset_counts();
    let library = Library::new();
    library.set_plugins(plugins(1_000));
    let view = PluginList::new(library);
    let host = Host::new(view.clone(), f32::INFINITY);
    let height = host.root.arranged_height().expect("arranged");
    assert_eq!(height, 400.0);
    assert!(built() <= 15, "{} rows built", built());
}

#[test]
fn empty_and_short_lists_show_every_row_from_the_top() {
    let (_view, library, host) = plugin_list(0);
    assert_eq!(
        host.visible(),
        [("header".to_string(), 8.0), ("footer".to_string(), 48.0)]
    );
    assert!(!host.wheel(-40.0), "nothing to scroll");
    library.set_plugins(plugins(1));
    host.layout();
    assert_eq!(host.visible()[1], ("p0".to_string(), 48.0));
    assert_eq!(host.visible().len(), 3);

    let list = NameList::new();
    let host = Host::new(list.clone(), VIEWPORT);
    assert!(host.visible().is_empty());
    assert!(!host.key(Key::Down));
    host.list.scroll_to_index(3);
    host.layout();
}

#[test]
fn rows_of_uneven_and_changing_height_stay_contiguous() {
    let (_view, library, host) = plugin_list(0);
    let items = plugins(200);
    for (index, item) in items.iter().enumerate() {
        item.set_height([10.0, 50.0, 24.0, 90.0][index % 4]);
    }
    library.set_plugins(items.clone());
    host.layout();
    let check = |host: &Host| {
        let visible = host.visible();
        for pair in visible.windows(2) {
            let Some(index) = pair[0].0.strip_prefix('p') else {
                continue;
            };
            let height = items[index.parse::<usize>().expect("a plugin row")].height();
            assert_eq!(pair[1].1 - pair[0].1, height + 16.0, "{visible:?}");
        }
    };
    check(&host);
    for _ in 0..30 {
        host.wheel(-37.0);
        check(&host);
    }
    // A live row's new height moves the rows below it.
    let (name, _) = host.visible()[0].clone();
    let index: usize = name[1..].parse().expect("a plugin row");
    items[index].set_height(33.0);
    host.layout();
    check(&host);
    for _ in 0..60 {
        host.wheel(37.0);
        check(&host);
    }
    assert!(host.shows("header"));
}

#[test]
fn wheel_input_is_handled_only_while_there_is_something_to_scroll() {
    let (_view, _library, host) = plugin_list(20);
    assert!(!host.wheel(10.0), "already at the top");
    assert!(host.wheel(-10.0));
    assert!(host.wheel(-100_000.0));
    assert!(host.shows("footer"));
    assert!(!host.wheel(-10.0), "already at the end");
    assert!(host.wheel(10.0));
}

#[test]
fn taps_select_then_click_and_source_assignment_reports_nothing() {
    let (view, library, host) = plugin_list(50);
    host.tap(60.0);
    assert_eq!(library.selected(), Some(1));
    assert_eq!(take_log(&view), ["select Some(1)", "click 1"]);
    // The selected row again: only the click.
    host.tap(60.0);
    assert_eq!(take_log(&view), ["click 1"]);

    library.set_selected(Some(3));
    host.layout();
    assert_eq!(host.list.selected_index(), Some(3));
    assert!(take_log(&view).is_empty());

    host.list.set_selection_mode(ListSelectionMode::None);
    host.tap(60.0);
    assert_eq!(library.selected(), Some(3));
    assert_eq!(take_log(&view), ["click 1"]);
}

#[test]
fn keyboard_moves_selects_scrolls_and_clicks() {
    let (view, library, host) = plugin_list(100);
    assert!(host.key(Key::Down));
    assert_eq!(library.selected(), Some(0));
    host.key(Key::Down);
    assert_eq!(library.selected(), Some(1));
    host.key(Key::PageDown);
    assert_eq!(library.selected(), Some(5));
    assert!(host.shows("p4"));
    host.key(Key::End);
    assert_eq!(library.selected(), Some(101));
    assert!(host.shows("footer"));
    host.key(Key::Down);
    assert_eq!(library.selected(), Some(101));
    host.key(Key::PageUp);
    assert_eq!(library.selected(), Some(97));
    host.key(Key::Up);
    host.key(Key::Home);
    assert_eq!(library.selected(), Some(0));
    assert!(host.shows("header"));
    take_log(&view);
    assert!(host.key(Key::Enter));
    assert_eq!(take_log(&view), ["click 0"]);

    library.set_selected(None);
    assert!(!host.key(Key::Escape));
    // Without selection the arrows still move the row Enter clicks.
    host.list.set_selection_mode(ListSelectionMode::None);
    host.key(Key::Down);
    host.key(Key::Down);
    host.key(Key::Enter);
    assert_eq!(library.selected(), None);
    assert_eq!(take_log(&view), ["click 1"]);
    assert!(!host.key(Key::Space));
    host.list.set_selection_mode(ListSelectionMode::Single);
    assert!(host.key(Key::Space));
    assert_eq!(library.selected(), Some(1));
}

#[test]
fn selection_follows_rc_items_and_clears_when_they_disappear() {
    let (view, library, host) = plugin_list(0);
    let items = plugins(100);
    library.set_plugins(items.clone());
    library.set_selected(Some(3));
    host.layout();
    assert!(take_log(&view).is_empty());

    // Reordered: `p2` moves from row 3 to row 100.
    let mut reversed = items.clone();
    reversed.reverse();
    library.set_plugins(reversed);
    host.layout();
    assert_eq!(library.selected(), Some(98));
    assert_eq!(take_log(&view), ["select Some(98)"]);
    // Filtered, and shifted by an inserted fixed row.
    library.set_plugins(vec![items[7].clone(), items[2].clone()]);
    view.set_show_notice(true);
    host.layout();
    assert_eq!(library.selected(), Some(3));
    take_log(&view);
    // Removed.
    library.set_plugins(vec![items[7].clone()]);
    host.layout();
    assert_eq!(library.selected(), None);
    assert_eq!(take_log(&view), ["select None"]);
    // New items together with a new selection: the assignment wins.
    library.set_selected(Some(2));
    host.layout();
    library.set_plugins(items.clone());
    library.set_selected(Some(5));
    host.layout();
    assert_eq!(library.selected(), Some(5));
    assert!(take_log(&view).is_empty());
}

#[test]
fn rows_of_kept_rc_items_are_not_rebuilt() {
    let (_view, library, host) = plugin_list(0);
    let items = plugins(5);
    library.set_plugins(items.clone());
    host.layout();
    let before = built();
    let mut reversed = items.clone();
    reversed.reverse();
    library.set_plugins(reversed);
    host.layout();
    assert_eq!(built(), before);
    let names: Vec<_> = host.visible().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["header", "p4", "p3", "p2", "p1"]);
    // A live row still follows its item, and a duplicate of an item gets its own row.
    items[4].set_name("renamed".to_string());
    library.set_plugins(vec![items[4].clone(), items[4].clone()]);
    host.layout();
    let names: Vec<_> = host.visible().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["header", "renamed", "renamed", "footer"]);
}

#[test]
fn a_callback_may_change_the_items_and_the_selection() {
    let (_view, library, host) = plugin_list(50);
    let weak = Rc::downgrade(&library);
    host.list.set_on_selection_changed(Box::new(move |_| {
        if let Some(library) = weak.upgrade() {
            library.set_plugins(plugins(3));
            library.set_selected(None);
        }
    }));
    host.tap(180.0);
    assert_eq!(library.selected(), None);
    assert!(host.shows("footer"));
    // The items vanish under a selection, whose report changes the items once more.
    library.set_selected(Some(2));
    host.layout();
    library.set_plugins(plugins(40));
    host.layout();
    assert_eq!(library.selected(), None);
    assert!(host.shows("footer"));
}

#[test]
fn plain_items_keep_the_selected_number_and_pair_their_elements() {
    let view = NameList::new();
    view.set_names((0..100).map(|index| index.to_string()).collect());
    let host = Host::new(view.clone(), 100.0);
    let names: Vec<_> = host.visible().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["item-0", "0", "item-1", "1", "item-2"]);

    host.tap(50.0);
    assert_eq!(host.list.selected_index(), Some(2));
    assert_eq!(
        view.taps(),
        1,
        "a lazily built row's handler reaches the component"
    );
    view.set_names(vec!["a".to_string()]);
    host.layout();
    assert_eq!(host.list.selected_index(), Some(2), "the number is kept");
    assert!(host.shows("item-a"));
}

#[test]
fn the_scrollbar_appears_on_overflow_pages_and_drags() {
    let (_view, library, host) = plugin_list(98);
    let x = 194.0;
    let left = RawPointerEventKind::Pressed(MouseButton::Left);
    let up = RawPointerEventKind::Released(MouseButton::Left);
    // 100 rows of 40: a 4000-tall content in 200, so a 24-tall thumb travels 176.
    host.send(left, x, 10.0);
    host.send(RawPointerEventKind::Moved, x, 98.0);
    let halfway = host.visible()[0].0.clone();
    assert!(halfway == "p46" || halfway == "p47", "{halfway}");
    // Another button does not end the drag.
    host.send(RawPointerEventKind::Pressed(MouseButton::Right), x, 98.0);
    host.send(RawPointerEventKind::Released(MouseButton::Right), x, 98.0);
    host.send(RawPointerEventKind::Moved, x, 5_000.0);
    assert!(host.shows("footer"));
    host.send(RawPointerEventKind::Moved, x, 10.0);
    assert!(host.shows("header"));
    host.send(up, x, 10.0);
    // A press on the track ends a thumb drag whose release never came.
    host.send(left, x, 10.0);
    host.send(left, x, 190.0);
    host.send(RawPointerEventKind::Moved, x, 100.0);
    assert_eq!(host.visible()[0].0, "p4");
    host.send(up, x, 100.0);
    host.send(left, x, 2.0);
    host.send(up, x, 2.0);
    // A press on the track pages, and selects nothing.
    host.send(left, x, 190.0);
    host.send(up, x, 190.0);
    assert_eq!(host.visible()[0].0, "p4");
    host.send(left, x, 2.0);
    host.send(up, x, 2.0);
    assert!(host.shows("header"));
    assert_eq!(library.selected(), None);
    // Everything fits: the same place belongs to the rows again.
    library.set_plugins(plugins(1));
    host.layout();
    host.send(left, x, 60.0);
    host.send(up, x, 60.0);
    assert_eq!(library.selected(), Some(1));
}

#[test]
fn the_list_is_the_only_tab_stop_and_takes_focus_from_a_press() {
    let (_view, _library, host) = plugin_list(20);
    fn stops(node: &Rc<dyn UIElementExt>) -> usize {
        usize::from(node.is_tab_stop()) + node.visual_children().iter().map(stops).sum::<usize>()
    }
    assert_eq!(stops(&host.root), 1);
    host.tap(60.0);
    assert_ne!(host.list.focus_state(), FocusState::Unfocused);
}

#[test]
fn rows_are_exposed_as_selectable_list_items() {
    let (_view, library, host) = plugin_list(20);
    library.set_selected(Some(1));
    host.layout();
    let semantics = host.root.accessibility_semantics().expect("a list");
    assert_eq!(semantics.role, AccessibilityRole::List);

    fn rows(node: &Rc<dyn UIElementExt>, out: &mut Vec<Rc<dyn UIElementExt>>) {
        if node
            .accessibility_semantics()
            .is_some_and(|semantics| semantics.role == AccessibilityRole::ListItem)
        {
            out.push(node.clone());
        }
        for child in node.visual_children() {
            rows(&child, out);
        }
    }
    let mut items = Vec::new();
    rows(&host.root, &mut items);
    let described: Vec<_> = items
        .iter()
        .take(3)
        .map(|item| {
            let semantics = item.accessibility_semantics().expect("a row");
            (semantics.label.expect("a name"), semantics.state.selected)
        })
        .collect();
    assert_eq!(
        described,
        [
            ("header".to_string(), Some(false)),
            ("p0".to_string(), Some(true)),
            ("p1".to_string(), Some(false)),
        ]
    );
    let snapshot = elwindui::core::accessibility::AccessibilityRuntime::new().rebuild(&host.root);
    assert_eq!(snapshot.roots.len(), 1);
    let children = &snapshot.roots[0].children;
    assert_eq!(
        children.len(),
        items.len(),
        "rows only, no scrollbar or template chrome"
    );

    assert!(items[2].perform_accessibility_action(AccessibilityAction::Select));
    assert_eq!(library.selected(), Some(2));
    host.list.set_selection_mode(ListSelectionMode::None);
    assert!(!items[2].perform_accessibility_action(AccessibilityAction::Select));
    let semantics = items[2].accessibility_semantics().expect("a row");
    assert_eq!(semantics.state.selected, None);
}

#[test]
fn lazy_regions_work_in_templates_and_nested_items() {
    reset_counts();
    let templated = TemplatedList::new();
    templated.set_plugins(plugins(500));
    let host = Host::new(templated.clone(), VIEWPORT);
    assert!(host.shows("p0"));
    assert!(live() <= MAX_ROWS);
    templated.set_plugins(plugins(1));
    host.layout();
    assert_eq!(host.visible().len(), 1);

    reset_counts();
    let grouped = GroupedLists::new();
    let groups: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|prefix| {
            let group = Library::new();
            let items = plugins(500);
            items[0].set_name(format!("{prefix}:p0"));
            group.set_plugins(items);
            group
        })
        .collect();
    grouped.set_groups(groups);
    let root: Rc<dyn UIElementExt> = grouped;
    layout_root(
        &root,
        Size {
            width: 200.0,
            height: 200.0,
        },
    );
    let mut texts = Vec::new();
    subtree_texts(&root, &mut texts);
    assert!(texts.contains(&"a:p0".to_string()) && texts.contains(&"b:p0".to_string()));
    assert!(live() <= 2 * MAX_ROWS, "{} rows are alive", live());
}

#[test]
fn unmounting_releases_every_row_and_the_component() {
    let (view, library, host) = plugin_list(100);
    host.list.scroll_to_index(60);
    host.layout();
    let children = CustomListViewExt::children(&*host.list);
    let weak_view = Rc::downgrade(&view);
    let weak_list = Rc::downgrade(&host.list);
    let root: Rc<dyn UIElementExt> = view.clone();
    unmount_subtree(&root);
    assert_eq!(live(), 0, "realized and detached rows are unmounted");
    drop((root, view, host));
    assert!(
        weak_view.upgrade().is_none(),
        "the lazy builder holds no strong owner"
    );

    // Neither the region's source nor the model keeps the list alive.
    let source = children
        .iter()
        .find_map(|child| elwindui::core::ui::as_lazy_items(child))
        .and_then(|items| items.source())
        .expect("the lazy region");
    assert_eq!(source.len(), 100);
    library.set_plugins(plugins(3));
    drop((source, children));
    assert!(weak_list.upgrade().is_none());
}

#[test]
fn a_row_that_needs_its_component_is_not_built_after_the_component_is_gone() {
    let view = NameList::new();
    view.set_names(vec!["a".to_string()]);
    let host = Host::new(view.clone(), VIEWPORT);
    let children = CustomListViewExt::children(&*host.list);
    let source = elwindui::core::ui::as_lazy_items(&children[0])
        .and_then(|items| items.source())
        .expect("the lazy region");
    assert!(source.build(0).is_some());
    let weak = Rc::downgrade(&view);
    drop((host, view));
    assert!(weak.upgrade().is_none());
    assert!(source.build(0).is_none());
}

#[test]
fn a_fixed_row_keeps_its_element_while_scrolled_away() {
    let (view, _library, host) = plugin_list(100);
    let header = CustomListViewExt::children(&*host.list)[0].clone();
    let before = built();
    host.list.scroll_to_index(80);
    host.layout();
    assert!(
        header.visual_parent().is_some(),
        "still in its row container"
    );
    assert!(!host.texts().contains(&"header".to_string()));
    host.list.scroll_to_index(0);
    host.layout();
    assert!(host.shows("header"));
    assert!(built() > before);
    assert!(Rc::ptr_eq(
        &header,
        &CustomListViewExt::children(&*host.list)[0]
    ));
    // An inserted conditional row is built and removed with its branch.
    view.set_show_notice(true);
    host.layout();
    assert_eq!(host.visible()[1].0, "notice");
    let alive = live();
    view.set_show_notice(false);
    host.layout();
    assert!(!host.texts().contains(&"notice".to_string()));
    assert!(live() <= alive);
}

#[test]
fn item_height_fixes_every_row() {
    let (_view, _library, host) = plugin_list(100);
    host.list.set_item_height(Some(50.0));
    host.layout();
    let tops: Vec<_> = host.visible().into_iter().map(|(_, top)| top).collect();
    assert_eq!(tops, [13.0, 63.0, 113.0, 163.0]);
    host.list.set_item_height(None);
    host.layout();
    assert_eq!(host.visible()[1].1, 48.0);
}

/// A press on a row that then leaves the tree is canceled with the row: the release neither
/// selects nor clicks, whether the item was removed, scrolled away, or is a parked fixed row.
#[test]
fn a_pressed_row_that_leaves_the_list_takes_no_later_input() {
    let press = RawPointerEventKind::Pressed(MouseButton::Left);
    let release = RawPointerEventKind::Released(MouseButton::Left);
    let removed: fn(&Library, &Host) = |library, _| library.set_plugins(Vec::new());
    let scrolled: fn(&Library, &Host) = |_, host| host.list.scroll_to_index(80);
    // Row 0 is the fixed header, row 1 the first item.
    for (y, leave) in [(60.0, removed), (60.0, scrolled), (20.0, scrolled)] {
        let (view, library, host) = plugin_list(100);
        host.send(press, 30.0, y);
        assert!(host.pointer.cancel(), "the press is captured");
        host.send(press, 30.0, y);
        leave(&library, &host);
        host.layout();
        assert!(!host.pointer.cancel(), "nothing is captured any more");
        host.send(release, 30.0, y);
        assert_eq!(library.selected(), None);
        assert!(take_log(&view).is_empty());
    }
}

/// The click after a selection names the same item's current row, and only while it exists.
#[test]
fn a_click_reports_the_row_the_item_has_after_the_selection_callback() {
    type Change = fn(&[Rc<Plugin>]) -> Vec<Rc<Plugin>>;
    let emptied: Change = |_| Vec::new();
    let reversed: Change = |items| items.iter().rev().cloned().collect();
    // Row 2 is `p1`; reversed, it is the ninth item, after the header.
    for (change, click) in [(emptied, None), (reversed, Some("click 9"))] {
        for from_two_way in [false, true] {
            let (view, library, host) = plugin_list(0);
            let items = plugins(10);
            library.set_plugins(items.clone());
            host.layout();
            let changed = Cell::new(false);
            let weak = Rc::downgrade(&library);
            let apply = move || {
                if let Some(library) = weak.upgrade()
                    && !changed.replace(true)
                {
                    library.set_plugins(change(&items));
                }
            };
            if from_two_way {
                host.list
                    .set_on_selected_index_change(Box::new(move |_| apply()));
            } else {
                host.list
                    .set_on_selection_changed(Box::new(move |_| apply()));
            }
            host.tap(100.0);
            let log = take_log(&view);
            let clicks: Vec<_> = log.iter().filter(|e| e.starts_with("click")).collect();
            assert_eq!(clicks, click.iter().collect::<Vec<_>>());
            assert_eq!(host.list.selected_index(), click.map(|_| 9));
            assert!(!log.contains(&"select Some(2)".to_string()), "{log:?}");
        }
    }
}

/// Until the next layout the rows on screen still stand for the items of the last one. An
/// accessibility action on such a row follows its item, and fails when the item is gone.
#[test]
fn an_accessibility_action_before_the_next_layout_follows_the_item() {
    use elwindui::core::accessibility::{
        AccessibilityId, AccessibilityRuntime, AccessibilitySnapshotNode,
    };
    type Change = fn(&mut Vec<Rc<Plugin>>);
    fn find(nodes: &[AccessibilitySnapshotNode], label: &str) -> Option<AccessibilityId> {
        nodes.iter().find_map(|node| {
            (node.semantics.label.as_deref() == Some(label))
                .then_some(node.id)
                .or_else(|| find(&node.children, label))
        })
    }
    let emptied: Change = |items| items.clear();
    let removed: Change = |items| drop(items.remove(1));
    let reversed: Change = |items| items.reverse();
    let prepended: Change = |items| items.insert(0, plugin("new"));
    // Row 2 is `p1`: the header comes first.
    for (change, row) in [
        (emptied, None),
        (removed, None),
        (reversed, Some(9)),
        (prepended, Some(3)),
    ] {
        for action in [AccessibilityAction::Select, AccessibilityAction::Activate] {
            let (view, library, host) = plugin_list(0);
            let mut items = plugins(10);
            library.set_plugins(items.clone());
            host.layout();
            let written = Rc::new(RefCell::new(Vec::new()));
            let log = written.clone();
            host.list
                .set_on_selected_index_change(Box::new(move |value| log.borrow_mut().push(value)));
            let runtime = AccessibilityRuntime::new();
            let snapshot = runtime.rebuild(&host.root);
            let id = find(&snapshot.roots, "p1").expect("p1 is on screen");

            change(&mut items);
            library.set_plugins(items);
            let performed = runtime.dispatch_action(id, action.clone());
            host.layout();

            assert_eq!(performed, row.is_some());
            assert_eq!(host.list.selected_index(), row);
            let expected: Vec<_> = row.map(Some).into_iter().collect();
            assert_eq!(*written.borrow(), expected, "every reported number");
            let clicked = action == AccessibilityAction::Activate;
            let mut events: Vec<_> = row
                .map(|row| format!("select Some({row})"))
                .into_iter()
                .collect();
            events.extend(row.filter(|_| clicked).map(|row| format!("click {row}")));
            assert_eq!(take_log(&view), events);
        }
    }
}

/// A selected item that moves is reported at its new row by the same step, before the action.
#[test]
fn selecting_a_row_before_the_next_layout_never_reports_an_old_number() {
    fn row(node: &Rc<dyn UIElementExt>, name: &str) -> Option<Rc<dyn UIElementExt>> {
        let is_row = node.accessibility_semantics().is_some_and(|semantics| {
            semantics.role == AccessibilityRole::ListItem
                && semantics.label.as_deref() == Some(name)
        });
        if is_row {
            return Some(node.clone());
        }
        node.visual_children()
            .iter()
            .find_map(|child| row(child, name))
    }
    for turn_off in [false, true] {
        let (_view, library, host) = plugin_list(0);
        let mut items = plugins(10);
        library.set_plugins(items.clone());
        library.set_selected(Some(1));
        host.layout();
        let written = Rc::new(RefCell::new(Vec::new()));
        let log = written.clone();
        let list = Rc::downgrade(&host.list);
        host.list
            .set_on_selected_index_change(Box::new(move |value| {
                log.borrow_mut().push(value);
                if turn_off && let Some(list) = list.upgrade() {
                    list.set_selection_mode(ListSelectionMode::None);
                }
            }));
        let p1 = row(&host.root, "p1").expect("p1 is on screen");
        items.reverse();
        library.set_plugins(items);
        // `p0`, selected, moves from row 1 to 10 and `p1` from row 2 to 9.
        let performed = p1.perform_accessibility_action(AccessibilityAction::Select);
        host.layout();
        assert_eq!(performed, !turn_off);
        let expected = if turn_off {
            vec![Some(10)]
        } else {
            vec![Some(10), Some(9)]
        };
        assert_eq!(*written.borrow(), expected);
    }
}

#[test]
fn tab_passes_the_list_in_one_step_whatever_its_rows_hold() {
    let page = StopPage::new();
    page.set_names((0..20).map(|index| index.to_string()).collect());
    let root: Rc<dyn UIElementExt> = page.clone();
    let size = Size {
        width: 200.0,
        height: 300.0,
    };
    layout_root(&root, size);
    let focus = FocusTracker::new();
    let focused = |direction| {
        assert!(focus.move_focus(&root, direction));
        let element = focus.focused().expect("focused");
        match element.as_any().downcast_ref::<Stop>() {
            Some(stop) => stop.name(),
            None => {
                assert!(element.as_any().is::<CustomListView>());
                "list".to_string()
            }
        }
    };
    use FocusDirection::{Next, Previous};
    let forward: Vec<_> = (0..4).map(|_| focused(Next)).collect();
    assert_eq!(forward, ["before", "list", "after", "before"]);
    let backward: Vec<_> = (0..3).map(|_| focused(Previous)).collect();
    assert_eq!(backward, ["after", "list", "before"]);

    // Content that took the focus itself, for example from a press, is left the same way.
    fn find(node: &Rc<dyn UIElementExt>, name: &str) -> Option<Rc<dyn UIElementExt>> {
        if node
            .as_any()
            .downcast_ref::<Stop>()
            .is_some_and(|stop| stop.name() == name)
        {
            return Some(node.clone());
        }
        node.visual_children()
            .iter()
            .find_map(|child| find(child, name))
    }
    for name in ["fixed", "1"] {
        let content = find(&root, name).expect("a realized row");
        assert!(focus.set_focus(&content, FocusState::Pointer));
        assert_eq!(focused(Next), "after");
        assert!(focus.set_focus(&content, FocusState::Pointer));
        assert_eq!(focused(Previous), "list");
        assert_eq!(focused(Previous), "before");
    }
}

#[test]
fn without_a_selection_mode_changed_items_leave_the_selected_index_alone() {
    let (view, library, host) = plugin_list(0);
    let items = plugins(10);
    library.set_plugins(items.clone());
    host.list.set_selection_mode(ListSelectionMode::None);
    library.set_selected(Some(3));
    host.layout();
    let reversed = items.iter().rev().cloned().collect();
    for changed in [reversed, vec![items[0].clone()], Vec::new()] {
        library.set_plugins(changed);
        host.layout();
        assert_eq!(library.selected(), Some(3));
        assert_eq!(host.list.selected_index(), Some(3));
    }
    assert!(take_log(&view).is_empty());
}

/// The application may keep an unmounted list: its rows and their subscriptions go all the same.
#[test]
fn an_unmounted_list_that_is_still_referenced_holds_no_rows() {
    fn row(node: &Rc<dyn UIElementExt>, name: &str) -> Option<Rc<dyn UIElementExt>> {
        if node
            .as_any()
            .downcast_ref::<PluginRow>()
            .is_some_and(|row| row.name() == name)
        {
            return Some(node.clone());
        }
        node.visual_children()
            .iter()
            .find_map(|child| row(child, name))
    }
    let (view, library, host) = plugin_list(100);
    let released = Rc::downgrade(&row(&host.root, "p0").expect("a realized row"));
    let kept = row(&host.root, "p1").expect("a realized row");
    let root: Rc<dyn UIElementExt> = view.clone();
    unmount_subtree(&root);
    assert!(released.upgrade().is_none());
    library.plugins()[1].set_name("renamed".to_string());
    let name = kept
        .as_any()
        .downcast_ref::<PluginRow>()
        .map(|row| row.name());
    assert_eq!(name.as_deref(), Some("p1"), "its subscription is gone");
    assert_eq!(host.list.selected_index(), None);
}

#[elwindui::viewmodel]
mod shared_text {
    pub struct Words {
        #[observable(default = Vec::new())]
        words: Vec<std::rc::Rc<str>>,
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct WordList {
    #[bindable]
    vm: Rc<Words>,
    body: view! {
        elwindui_custom_controls::CustomListView {
            selected_index: Some(1)
            for word in vm.words { TextBlock { text: format!("{word}") } }
        }
    },
}

#[elwindui::component]
impl WordList {}

/// The selection follows an `Rc` item, also one without a size (Issue #468).
#[test]
fn the_selection_follows_unsized_items() {
    let (a, b): (Rc<str>, Rc<str>) = ("a".into(), "b".into());
    let vm = Words::new();
    vm.set_words(vec![a.clone(), b.clone()]);
    let view: Rc<dyn UIElementExt> = WordList::new(vm.clone());
    layout_root(
        &view,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    assert_eq!(find_list(&view).unwrap().selected_index(), Some(1));
    vm.set_words(vec![b, a]);
    layout_root(
        &view,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    assert_eq!(find_list(&view).unwrap().selected_index(), Some(0));
}

thread_local! {
    static ON_ENTER: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

#[elwindui::component(inherits VerticalLayout)]
struct RemovingRow {
    body: view! {
        on_mount {
            LIVE.with(|count| count.set(count.get() + 1));
            let on_enter = ON_ENTER.with(|hook| hook.borrow().clone());
            if let Some(on_enter) = on_enter { on_enter(); }
        }
        on_unmount { LIVE.with(|count| count.set(count.get() - 1)); }
        TextBlock { text: "row" }
    },
}

#[elwindui::component]
impl RemovingRow {}

#[elwindui::component(inherits VerticalLayout)]
struct RemovedList {
    #[prop(default = true)]
    shown: bool,
    body: view! {
        if shown {
            elwindui_custom_controls::CustomListView {
                for n in vec![1, 2, 3] { RemovingRow {} TextBlock { text: format!("{n}") } }
            }
        }
    },
}

#[elwindui::component]
impl RemovedList {}

/// A row may remove the list while the list builds it (Issue #468).
#[test]
fn a_row_that_removes_the_list_is_unmounted() {
    reset_counts();
    let list = RemovedList::new();
    let target = Rc::downgrade(&list);
    ON_ENTER.set(Some(Rc::new(move || {
        if live() == 2
            && let Some(list) = target.upgrade()
        {
            list.set_shown(false);
        }
    })));
    let view: Rc<dyn UIElementExt> = list;
    layout_root(
        &view,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    assert!(find_list(&view).is_none());
    assert_eq!(live(), 0);
    ON_ENTER.set(None);
}
