//! Issue #422: rows a virtualized list builds on demand read and follow the values of the component
//! around the `for`, as eager rows do (`elwindui/tests/for_row_component_state.rs`). Issue #425:
//! their handlers use the item.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::Cell;
use std::rc::Rc;

use elwindui::core::base::Size;
use elwindui::core::ui::{TextBlock, UIElementExt, layout_root};

thread_local! {
    static BUILT: Cell<usize> = const { Cell::new(0) };
    static EVALUATED: Cell<usize> = const { Cell::new(0) };
}

/// Counts evaluations of the value it is part of.
fn probe() -> &'static str {
    EVALUATED.with(|count| count.set(count.get() + 1));
    ""
}

fn evaluated() -> usize {
    EVALUATED.with(|count| count.replace(0))
}

#[elwindui::viewmodel]
mod entry_model {
    pub struct Entry {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = Vec::new())]
        parts: Vec<std::rc::Rc<crate::Entry>>,
    }
}

#[elwindui::viewmodel]
mod page_model {
    pub struct Page {
        #[observable(default = String::from("t"))]
        title: String,
    }
}

fn entry(name: &str) -> Rc<Entry> {
    let entry = Entry::new();
    entry.set_name(name.to_string());
    entry
}

#[elwindui::component(inherits VerticalLayout)]
struct Row {
    #[prop(default = String::new())]
    text: String,
    body: view! {
        on_mount { BUILT.with(|count| count.set(count.get() + 1)); }
        height: 20.0
        TextBlock { text: text }
    },
}

#[elwindui::component]
impl Row {}

#[elwindui::component(inherits VerticalLayout)]
struct EntryList {
    #[bindable]
    vm: Rc<Page>,
    #[prop(default = Vec::new())]
    entries: Vec<Rc<Entry>>,
    #[state(default = 1)]
    count: i32,
    body: view! {
        elwindui_custom_controls::CustomListView {
            item_height: 20.0
            show_separators: false
            for it in entries {
                Row { text: format!("{}:{count}:{}", it.name, vm.title) }
            }
        }
    },
}

#[elwindui::component]
impl EntryList {}

/// The rows of each entry's own `for`, inside a row that is built on demand.
#[elwindui::component(inherits VerticalLayout)]
struct NestedList {
    #[prop(default = Vec::new())]
    entries: Vec<Rc<Entry>>,
    #[prop(default = 1)]
    count: i32,
    body: view! {
        elwindui_custom_controls::CustomListView {
            show_separators: false
            for it in entries {
                VerticalLayout {
                    height: 20.0
                    for part in it.parts {
                        TextBlock { text: format!("{}/{}/{count}", it.name, part.name) }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl NestedList {}

#[elwindui::component(inherits Control)]
struct TemplatedEntryList {
    #[prop(default = Vec::new())]
    entries: Vec<Rc<Entry>>,
    #[prop(default = Vec::new())]
    names: Vec<String>,
    #[prop(default = 1)]
    count: i32,
    #[prop(default = 1)]
    other: i32,
    template: template_view!(|this: Self| {
        elwindui_custom_controls::CustomListView {
            item_height: 20.0
            show_separators: false
            for it in this.entries {
                Row { text: format!("{}:{}{}", it.name, this.count, probe()) }
            }
            for name in this.names {
                Row { text: format!("{name}:{}", this.count) }
            }
        }
    }),
}

#[elwindui::component]
impl TemplatedEntryList {}

fn texts(view: &Rc<impl UIElementExt>) -> Vec<String> {
    fn collect(node: &Rc<dyn UIElementExt>, out: &mut Vec<String>) {
        if let Some(text) = node.as_any().downcast_ref::<TextBlock>() {
            out.push(text.text.borrow().clone());
        }
        for child in node.visual_children() {
            collect(&child, out);
        }
    }
    let mut out = Vec::new();
    for child in view.visual_children() {
        collect(&child, &mut out);
    }
    out
}

fn layout(view: &Rc<impl UIElementExt>, height: f32) {
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 200.0,
            height,
        },
    );
}

fn built() -> usize {
    BUILT.with(|count| count.replace(0))
}

#[test]
fn realized_rows_follow_without_being_built_again() {
    let vm = Page::new();
    let view = elwindui::new!(EntryList(vm: Rc::clone(&vm)));
    let entries: Vec<_> = (0..1000).map(|index| entry(&index.to_string())).collect();
    view.set_entries(entries.clone());
    layout(&view, 60.0);
    let realized = built();
    assert!((3..100).contains(&realized), "{realized}");
    assert_eq!(texts(&view)[0], "0:1:t");

    view.set_count(2);
    vm.set_title("T".to_string());
    entries[0].set_name("zero".to_string());
    layout(&view, 60.0);
    assert_eq!(texts(&view)[..2], ["zero:2:T", "1:2:T"]);
    assert_eq!(built(), 0, "a realized row was built again");

    // A row built later starts from the current values, and discarded rows let go of their item.
    view.set_entries(entries[500..].to_vec());
    layout(&view, 60.0);
    assert_eq!(texts(&view)[0], "500:2:T");
    assert_eq!(Rc::strong_count(&entries[0]), 1);

    let weak = Rc::downgrade(&view);
    drop(view);
    assert!(weak.upgrade().is_none(), "the rows kept the component");
}

#[test]
fn a_nested_for_in_a_realized_row_follows_the_outer_item_and_the_component() {
    let view = NestedList::new();
    let (a, x) = (entry("a"), entry("x"));
    a.set_parts(vec![Rc::clone(&x)]);
    view.set_entries(vec![Rc::clone(&a)]);
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["a/x/1"]);
    a.set_name("A".to_string());
    x.set_name("X".to_string());
    view.set_count(2);
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["A/X/2"]);
    a.set_parts(vec![x, entry("y")]);
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["A/X/2", "A/y/2"]);
}

#[test]
fn realized_template_rows_follow_the_templated_parent() {
    let view = TemplatedEntryList::new();
    let a = entry("a");
    view.set_entries(vec![Rc::clone(&a)]);
    view.set_names(vec!["n".to_string()]);
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["a:1", "n:1"]);
    built();
    evaluated();
    view.set_other(2);
    a.set_parts(vec![entry("p")]);
    layout(&view, 60.0);
    assert_eq!(evaluated(), 0, "an unrelated change");
    view.set_count(2);
    layout(&view, 60.0);
    assert_eq!(evaluated(), 1);
    assert_eq!(texts(&view), ["a:2", "n:2"]);
    assert_eq!(built(), 0);
    view.set_names(vec!["m".to_string()]);
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["a:2", "m:2"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct NameList {
    #[prop(default = Vec::new())]
    names: Vec<String>,
    #[prop(default = 1)]
    count: i32,
    body: view! {
        elwindui_custom_controls::CustomListView {
            item_height: 20.0
            show_separators: false
            for name in names {
                Row { text: format!("{name}:{count}") }
            }
        }
    },
}

#[elwindui::component]
impl NameList {}

#[test]
fn realized_rows_of_items_without_identity_stay_while_their_collection_does() {
    let view = NameList::new();
    view.set_names(vec!["a".to_string(), "b".to_string()]);
    layout(&view, 60.0);
    built();
    view.set_count(2);
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["a:2", "b:2"]);
    assert_eq!(built(), 0, "a realized row was built again");
    view.set_names(vec!["c".to_string()]);
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["c:2"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct TapList {
    #[prop(default = Vec::new())]
    entries: Vec<Rc<Entry>>,
    #[state(default = String::new())]
    log: String,
    body: view! {
        elwindui_custom_controls::CustomListView {
            item_height: 20.0
            show_separators: false
            for it in entries {
                Row { text: it.name on_tapped: |_event| { log = it.name(); } }
            }
        }
    },
}

#[elwindui::component]
impl TapList {}

#[test]
fn a_realized_row_handler_uses_its_item() {
    fn find_rows(node: &Rc<dyn UIElementExt>, out: &mut Vec<Rc<dyn UIElementExt>>) {
        if node.as_any().downcast_ref::<Row>().is_some() {
            out.push(Rc::clone(node));
        }
        for child in node.visual_children() {
            find_rows(&child, out);
        }
    }
    let view = TapList::new();
    let entries = vec![entry("a"), entry("b")];
    view.set_entries(entries.clone());
    layout(&view, 60.0);
    let mut rows = Vec::new();
    find_rows(&(view.clone() as Rc<dyn UIElementExt>), &mut rows);
    elwindui::core::ui::dispatch_routed(
        &rows[1],
        "on_tapped",
        &elwindui::core::input::TappedEventArgs {
            position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
            modifiers: Default::default(),
        },
        &elwindui::core::input::RoutedEventArgs::default(),
    );
    assert_eq!(view.log(), "b");
    rows.clear();
    view.set_entries(Vec::new());
    layout(&view, 60.0);
    assert_eq!(Rc::strong_count(&entries[1]), 1);
}

#[elwindui::component(inherits VerticalLayout)]
struct BoundEntryList {
    #[prop(default = vec![entry("a")])]
    entries: Vec<Rc<Entry>>,
    #[prop(default = Some("x".to_string()))]
    label: Option<String>,
    #[prop(default = 1)]
    other: i32,
    body: view! {
        elwindui_custom_controls::CustomListView {
            item_height: 20.0
            show_separators: false
            if let Some(shown) = label {
                for it in entries {
                    Row { text: format!("{}{shown}{}", it.name, probe()) }
                }
            }
            Row { text: format!("{other}") }
        }
    },
}

#[elwindui::component]
impl BoundEntryList {}

#[test]
fn realized_rows_follow_a_plain_binding_only_when_its_subject_changes() {
    let view = BoundEntryList::new();
    layout(&view, 60.0);
    assert_eq!(texts(&view), ["ax", "1"]);
    built();
    evaluated();
    view.set_other(2);
    layout(&view, 60.0);
    assert_eq!(evaluated(), 0, "an unrelated change");
    view.set_label(Some("y".to_string()));
    layout(&view, 60.0);
    assert_eq!(evaluated(), 1);
    assert_eq!(built(), 0);
    assert_eq!(texts(&view), ["ay", "2"]);
}

/// Issue #468: a branch directly in the `for` is a row of the list of its own, whatever it shows.
#[elwindui::component(inherits VerticalLayout)]
struct BranchList {
    #[bindable]
    vm: Rc<Page>,
    #[prop(default = Vec::new())]
    entries: Vec<Rc<Entry>>,
    #[prop(default = "-".to_string())]
    marked: String,
    body: view! {
        elwindui_custom_controls::CustomListView {
            item_height: 20.0
            show_separators: false
            for it in entries {
                Row { text: it.name }
                if it.name == marked { Row { text: format!("{}!{}", it.name, vm.title) } }
            }
        }
    },
}

#[elwindui::component]
impl BranchList {}

#[test]
fn a_branch_in_a_row_built_on_demand() {
    let page = Page::new();
    let view = elwindui::new!(BranchList(vm: Rc::clone(&page)));
    let entries: Vec<_> = (0..50).map(|index| entry(&format!("e{index}"))).collect();
    view.set_entries(entries.clone());
    layout(&view, 60.0);
    let shown = texts(&view);
    assert!(
        shown.len() < 40,
        "only the visible rows are built: {shown:?}"
    );
    assert_eq!(shown[..2], ["e0", "e1"]);
    built();

    view.set_marked("e1".to_string());
    layout(&view, 60.0);
    assert_eq!(texts(&view)[..4], ["e0", "e1", "e1!t", "e2"]);
    assert_eq!(built(), 1, "only the arm is built");
    page.set_title("u".to_string());
    assert_eq!(texts(&view)[2], "e1!u");
    entries[1].set_name("other".to_string());
    layout(&view, 60.0);
    assert_eq!(texts(&view)[..3], ["e0", "other", "e2"]);
}
