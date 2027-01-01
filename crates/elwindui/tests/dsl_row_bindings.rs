//! Issue #468: `<=>` in a `for` row writes back, and a row that is removed or unmounted leaves
//! nothing on its item.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::rc::Rc;

use elwindui::component;
use elwindui::core::accessibility::AccessibilityAction;
use elwindui::core::ui::{UIElementExt, unmount_subtree};
use elwindui::ui::{TextArea, TextBlock, TextBox};

#[elwindui::environment_key(name = row_tag, value = String, default = "default".to_string())]
struct RowTag;

#[elwindui::viewmodel]
mod leaves_of_items {
    use std::rc::Rc;
    pub struct Leaf {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = Vec::new())]
        leaves: Vec<Rc<Leaf>>,
    }
}

fn leaf(name: &str) -> Rc<Leaf> {
    let leaf = Leaf::new();
    leaf.set_name(name.to_string());
    leaf
}

#[elwindui::viewmodel]
mod models {
    use std::rc::Rc;
    pub struct Item {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = 0)]
        count: i32,
        #[observable(default = false)]
        open: bool,
        #[observable(default = None)]
        child: Option<Rc<Item>>,
        #[observable(default = Leaf::new())]
        inner: Rc<Leaf>,
        #[observable(default = Vec::new())]
        items: Vec<Rc<Item>>,
    }
}

fn item(name: &str) -> Rc<Item> {
    let item = Item::new();
    item.set_name(name.to_string());
    item
}

fn leaves<T: 'static>(element: &Rc<dyn UIElementExt>, out: &mut Vec<Rc<dyn UIElementExt>>) {
    if element.as_any().is::<T>() {
        out.push(element.clone());
    }
    element
        .visual_children()
        .iter()
        .for_each(|child| leaves::<T>(child, out));
}

fn texts(view: &Rc<impl UIElementExt>) -> Vec<String> {
    let mut found = Vec::new();
    leaves::<TextBlock>(&(view.clone() as Rc<dyn UIElementExt>), &mut found);
    let text = |element: &Rc<dyn UIElementExt>| {
        let text = element
            .as_any()
            .downcast_ref::<TextBlock>()
            .expect("a text");
        text.text.borrow().clone()
    };
    found.iter().map(text).collect()
}

/// Types its index into one `TextArea` (in order) or the `TextBox` that follows them.
fn type_into(view: &Rc<impl UIElementExt>, index: usize) {
    let root = view.clone() as Rc<dyn UIElementExt>;
    let (mut inputs, mut boxes) = (Vec::new(), Vec::new());
    leaves::<TextArea>(&root, &mut inputs);
    leaves::<TextBox>(&root, &mut boxes);
    inputs.append(&mut boxes);
    let action = AccessibilityAction::SetText(index.to_string());
    let input = inputs[index].as_any();
    let accepted = match input.downcast_ref::<TextArea>() {
        Some(area) => area.perform_accessibility_action(action),
        None => input
            .downcast_ref::<TextBox>()
            .expect("a text box")
            .perform_accessibility_action(action),
    };
    assert!(accepted, "input {index}");
}

// --- writing back --------------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Inputs {
    #[bindable]
    vm: Rc<Item>,
    body: view! {
        for it in vm.items {
            TextArea { text <=> it.name }
            VerticalLayout { TextArea { text <=> it.name, opacity: 0.5, on_tapped: |_| {} } }
            if it.open { TextArea { text <=> it.name } }
            if let Some(c) = it.child { TextArea { text <=> c.name } }
            TextBox { text <=> it.name }
        }
    },
}

#[component]
impl Inputs {}

#[test]
fn two_way_in_a_row_writes_back() {
    let (vm, a, child) = (item("vm"), item("a"), item("c"));
    a.set_open(true);
    a.set_child(Some(child.clone()));
    vm.set_items(vec![a.clone()]);
    let view = Inputs::new(vm);
    for (index, expected) in [["0", "c"], ["1", "c"], ["2", "c"], ["2", "3"], ["4", "3"]]
        .into_iter()
        .enumerate()
    {
        type_into(&view, index);
        assert_eq!([a.name(), child.name()], expected, "input {index}");
    }
}

#[elwindui::store]
mod shared_store {
    pub struct Shared {
        #[observable(default = String::new())]
        title: String,
    }
}

#[component(inherits VerticalLayout)]
struct OtherTargets {
    #[bindable]
    vm: Rc<Item>,
    body: view! {
        for it in vm.items {
            TextArea { text <=> Shared::instance().title }
            TextArea { text <=> vm.inner.name }
            for sub in it.items {
                TextArea { text <=> sub.name }
                TextArea { text <=> it.name }
                VerticalLayout { for leaf in sub.items { TextArea { text <=> leaf.name } } }
            }
        }
        if let Some(c) = vm.child {
            for it in vm.items { TextArea { text <=> c.name, opacity: it.count as f32 + 1.0 } }
        }
    },
}

#[component]
impl OtherTargets {}

/// The items of every `for` around an input, and what an input outside a row can write.
#[test]
fn two_way_in_a_row_writes_to_other_targets() {
    let [vm, a, b, c, child] = ["vm", "a", "b", "c", "child"].map(item);
    vm.set_child(Some(child.clone()));
    b.set_items(vec![c.clone()]);
    a.set_items(vec![b.clone()]);
    vm.set_items(vec![a.clone()]);
    let view = OtherTargets::new(vm.clone());
    for index in 0..6 {
        type_into(&view, index);
    }
    assert_eq!(Shared::instance().title(), "0");
    assert_eq!(vm.inner().name(), "1");
    assert_eq!(
        [&b, &a, &c, &child].map(|item| item.name()),
        ["2", "3", "4", "5"]
    );
    vm.set_inner(leaf("new"));
    type_into(&view, 1);
    assert_eq!(vm.inner().name(), "1");
}

#[component(inherits VerticalLayout)]
struct ItemsOfOwners {
    #[bindable]
    vm: Rc<Item>,
    #[prop(default = None)]
    picked: Option<Rc<Item>>,
    body: view! {
        if let Some(c) = vm.child {
            for it in c.items {
                TextArea { text <=> it.name }
                if let Some(g) = it.child { for q in g.items { TextArea { text <=> q.name } } }
            }
            if let Some(d) = c.child { for it in d.items { TextArea { text <=> it.name } } }
        }
        for it in vm.inner.leaves { TextArea { text <=> it.name } }
        if let Some(p) = picked { for it in p.items { TextArea { text <=> it.name } } }
    },
}

#[component]
impl ItemsOfOwners {}

#[component(inherits Control)]
struct ItemsInTemplate {
    #[bindable]
    vm: Rc<Item>,
    template: template_view!(|t: Self| {
        VerticalLayout {
            for it in t.vm.items { TextArea { text <=> it.name } }
            if let Some(c) = t.vm.child { for it in c.items { TextArea { text <=> it.name } } }
        }
    }),
}

#[component]
impl ItemsInTemplate {}

/// The collection of a `for` may belong to the value of an arm, or to an owner further down.
#[test]
fn two_way_in_a_row_reaches_the_items_of_an_arm_value() {
    let [vm, child, a, grandchild, b, c, d, picked, e, own] = [
        "vm",
        "child",
        "a",
        "grandchild",
        "b",
        "c",
        "d",
        "picked",
        "e",
        "own",
    ]
    .map(item);
    grandchild.set_items(vec![b.clone()]);
    a.set_child(Some(grandchild));
    child.set_items(vec![a.clone()]);
    c.set_items(vec![d.clone()]);
    child.set_child(Some(c));
    vm.set_child(Some(child.clone()));
    vm.set_items(vec![own.clone()]);
    picked.set_items(vec![e.clone()]);
    let view = ItemsOfOwners::new(vm.clone());
    view.set_picked(Some(picked));
    let deep = leaf("deep");
    vm.inner().set_leaves(vec![deep.clone()]);
    for index in 0..5 {
        type_into(&view, index);
    }
    assert_eq!(
        [&a, &b, &d, &e].map(|item| item.name()),
        ["0", "1", "2", "4"]
    );
    assert_eq!(deep.name(), "3");

    let areas = |view: &Rc<ItemsOfOwners>| {
        let mut found = Vec::new();
        leaves::<TextArea>(&(view.clone() as Rc<dyn UIElementExt>), &mut found);
        found
    };
    // The row of an item that stays is kept.
    let first = areas(&view)[0].clone();
    child.set_items(vec![a.clone(), item("late")]);
    assert!(Rc::ptr_eq(&first, &areas(&view)[0]));

    let control = ItemsInTemplate::new(vm);
    assert!(control.apply_template());
    type_into(&control, 0);
    type_into(&control, 1);
    assert_eq!([&own, &a].map(|item| item.name()), ["0", "1"]);
}

#[derive(Clone, Debug)]
pub struct Plain {
    lab: String,
}

impl Plain {
    fn lab(&self) -> String {
        self.lab.clone()
    }
}

#[elwindui::viewmodel]
mod plain_items {
    use std::rc::Rc;
    pub struct Shelf {
        #[observable(default = Vec::new())]
        strings: Vec<Rc<String>>,
        #[observable(default = Vec::new())]
        slices: Vec<Rc<str>>,
        #[observable(default = Vec::new())]
        plains: Vec<Rc<Plain>>,
        #[observable(default = None)]
        next: Option<Rc<Shelf>>,
    }
}

#[component(inherits VerticalLayout)]
struct Caption {
    #[prop(default = String::new())]
    l: String,
    body: view! { TextBlock { text: l } },
}

#[component]
impl Caption {}

#[component(inherits VerticalLayout)]
struct PlainRows {
    #[bindable]
    vm: Rc<Shelf>,
    body: view! {
        for it in vm.strings { Caption { l: format!("{it}") } }
        if let Some(c) = vm.next {
            for it in c.strings { Caption { l: format!("{it}") } TextBlock { text: format!("{it}") } }
            for it in c.slices { Caption { l: format!("{it}") } TextBlock { text: format!("{it}") } }
            for it in c.plains { Caption { l: it.lab() } TextBlock { text: format!("{}", it.lab()) } }
        }
    },
}

#[component]
impl PlainRows {}

/// A `for` takes any `Rc<T>`, whether or not `T` publishes changes.
#[test]
fn rows_of_shared_values_that_are_no_models() {
    let (vm, next) = (Shelf::new(), Shelf::new());
    vm.set_strings(vec![Rc::new("s".to_string())]);
    next.set_strings(vec![Rc::new("t".to_string())]);
    next.set_slices(vec!["u".into()]);
    next.set_plains(vec![Rc::new(Plain {
        lab: "v".to_string(),
    })]);
    vm.set_next(Some(next.clone()));
    let view = PlainRows::new(vm);
    assert_eq!(texts(&view), ["s", "t", "t", "u", "u", "v", "v"]);
    next.set_slices(vec!["u".into(), "w".into()]);
    assert_eq!(texts(&view), ["s", "t", "t", "u", "u", "w", "w", "v", "v"]);
}

// --- leaks ---------------------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Branches {
    #[bindable]
    vm: Rc<Item>,
    body: view! {
        for it in vm.items {
            if it.open { TextBlock { text: it.name } }
            VerticalLayout { if it.count > 0 { TextBlock { text: format!("{}", it.count) } } }
            if let Some(c) = it.child { TextBlock { text: c.name } }
            TextArea { text <=> it.name }
        }
    },
}

#[component]
impl Branches {}

/// A branch of a row subscribes to the item that the row itself subscribes to.
#[test]
fn a_removed_row_with_branches_releases_its_item() {
    let (vm, a, child) = (item("vm"), item("a"), item("c"));
    a.set_open(true);
    a.set_count(1);
    a.set_child(Some(child.clone()));
    let view = Branches::new(vm.clone());
    let counts = (Rc::strong_count(&a), Rc::strong_count(&child));
    for _ in 0..3 {
        vm.set_items(vec![a.clone()]);
        assert_eq!(texts(&view), ["a", "1", "c"]);
        let root = view.clone() as Rc<dyn UIElementExt>;
        let mut shown = Vec::new();
        leaves::<TextBlock>(&root, &mut shown);
        let elements: Vec<_> = shown.iter().map(Rc::downgrade).collect();
        drop(shown);
        vm.set_items(Vec::new());
        assert!(texts(&view).is_empty());
        assert!(elements.iter().all(|element| element.upgrade().is_none()));
        assert_eq!((Rc::strong_count(&a), Rc::strong_count(&child)), counts);
    }
    vm.set_items(vec![a.clone()]);
    let weak = Rc::downgrade(&view);
    unmount_subtree(&(view.clone() as Rc<dyn UIElementExt>));
    drop(view);
    assert!(weak.upgrade().is_none());
    vm.set_items(Vec::new());
    assert_eq!((Rc::strong_count(&a), Rc::strong_count(&child)), counts);
}

// --- environment scopes --------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Tagged {
    #[environment(row_tag)]
    tag: String,
    body: view! { TextBlock { text: tag } },
}

#[component]
impl Tagged {}

#[component(inherits VerticalLayout)]
struct TaggedRows {
    #[bindable]
    vm: Rc<Item>,
    #[prop(default = "!".to_string())]
    mark: String,
    body: view! {
        for it in vm.items {
            EnvironmentScope { row_tag: it.name Tagged {} }
            VerticalLayout { EnvironmentScope { row_tag: format!("{}{mark}", it.name) Tagged {} } }
            EnvironmentScope { row_tag: it.inner.name Tagged {} }
            if !it.open { EnvironmentScope { row_tag: it.name Tagged {} } }
            if let Some(c) = it.child { EnvironmentScope { row_tag: c.name Tagged {} } }
        }
    },
}

#[component]
impl TaggedRows {}

#[test]
fn a_scope_in_a_row_follows_the_item() {
    let (vm, a, child, inner) = (item("vm"), item("a"), item("c"), leaf("i"));
    a.set_child(Some(child.clone()));
    a.set_inner(inner.clone());
    vm.set_items(vec![a.clone()]);
    let view = TaggedRows::new(vm);
    assert_eq!(texts(&view), ["a", "a!", "i", "a", "c"]);
    a.set_name("b".to_string());
    assert_eq!(texts(&view), ["b", "b!", "i", "b", "c"]);
    inner.set_name("j".to_string());
    child.set_name("d".to_string());
    view.set_mark("?".to_string());
    assert_eq!(texts(&view), ["b", "b?", "j", "b", "d"]);
    a.set_inner(leaf("k"));
    assert_eq!(texts(&view), ["b", "b?", "k", "b", "d"]);
}

// --- comparisons ---------------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Compared {
    #[prop(default = vec![1, 2])]
    numbers: Vec<i32>,
    #[prop(default = 2)]
    picked: i32,
    body: view! {
        for n in numbers {
            TextBlock { text: format!("{} {same}", n == picked, same = n > picked) }
        }
    },
}

#[component]
impl Compared {}

#[test]
fn an_item_is_compared_by_value_inside_a_macro() {
    let view = Compared::new();
    assert_eq!(texts(&view), ["false false", "true false"]);
    view.set_picked(1);
    assert_eq!(texts(&view), ["true false", "false true"]);
}
