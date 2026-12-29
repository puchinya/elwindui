//! Issue #422: the rows of a `for` read values from outside themselves — the component's fields,
//! owner paths, outer items — and follow them while they are on screen, without being rebuilt.
//! `elwindui-custom-controls/tests/for_row_component_state.rs` covers rows built on demand.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::Cell;
use std::rc::Rc;

use elwindui::core::ui::{TextBlock, UIElementExt, unmount_subtree};

fn collect(node: &Rc<dyn UIElementExt>, out: &mut Vec<Rc<dyn UIElementExt>>) {
    if node.as_any().downcast_ref::<TextBlock>().is_some() {
        out.push(Rc::clone(node));
    }
    for child in node.visual_children() {
        collect(&child, out);
    }
}

fn blocks(root: &dyn UIElementExt) -> Vec<Rc<dyn UIElementExt>> {
    let mut out = Vec::new();
    for child in root.visual_children() {
        collect(&child, &mut out);
    }
    out
}

fn texts(root: &dyn UIElementExt) -> Vec<String> {
    blocks(root)
        .iter()
        .map(|node| {
            let text = node.as_any().downcast_ref::<TextBlock>().unwrap();
            text.text.borrow().clone()
        })
        .collect()
}

/// Runs `change` and checks that the same text elements are still there.
fn keeping_rows(root: &dyn UIElementExt, change: impl FnOnce()) {
    let before = blocks(root);
    change();
    let after = blocks(root);
    assert_eq!(before.len(), after.len());
    for (before, after) in before.iter().zip(&after) {
        assert!(Rc::ptr_eq(before, after), "a row was rebuilt");
    }
}

#[elwindui::viewmodel]
mod item_model {
    pub struct Item {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = Vec::new())]
        subs: Vec<std::rc::Rc<crate::Item>>,
        #[observable(default = Vec::new())]
        tags: Vec<String>,
        #[observable(default = String::new())]
        note: String,
    }
}

fn item(name: &str) -> Rc<Item> {
    let item = Item::new();
    item.set_name(name.to_string());
    item
}

#[elwindui::viewmodel]
mod detail_model {
    pub struct Detail {
        #[observable(default = String::from("d"))]
        label: String,
    }
}

#[elwindui::viewmodel]
mod list_model {
    pub struct ListModel {
        #[observable(default = Vec::new())]
        items: Vec<std::rc::Rc<crate::Item>>,
        #[observable(default = Vec::new())]
        tags: Vec<String>,
        #[observable(default = String::from("t"))]
        title: String,
        #[observable(default = crate::Detail::new())]
        detail: std::rc::Rc<crate::Detail>,
    }
}

#[elwindui::environment_key(name = for_row_accent, value = String, default = String::from("plain"))]
pub struct ForRowAccent;

#[elwindui::environment_key(name = for_row_scoped, value = String, default = String::from("none"))]
pub struct ForRowScoped;

#[elwindui::component(inherits VerticalLayout)]
struct FieldRows {
    #[param]
    fixed: String,
    #[prop(default = 1)]
    count: i32,
    #[state(default = String::from("s"))]
    state: String,
    #[computed(expr = count * 10)]
    tenfold: i32,
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    body: view! {
        for it in items {
            TextBlock { text: fixed }
            TextBlock { text: state }
            TextBlock { text: format!("{}:{}", it.name, count) }
            TextBlock { text: format!("{state}/{tenfold}") }
        }
    },
}

#[elwindui::component]
impl FieldRows {}

#[test]
fn rows_read_and_follow_every_kind_of_own_field() {
    let view = elwindui::new!(FieldRows(fixed: "f".to_string()));
    let a = item("a");
    view.set_items(vec![Rc::clone(&a), item("b")]);
    assert_eq!(
        texts(&*view),
        ["f", "s", "a:1", "s/10", "f", "s", "b:1", "s/10"]
    );

    keeping_rows(&*view, || {
        view.set_count(2);
        view.set_state("S".to_string());
        a.set_name("A".to_string());
    });
    assert_eq!(
        texts(&*view),
        ["f", "S", "A:2", "S/20", "f", "S", "b:2", "S/20"]
    );
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerRows {
    #[bindable]
    vm: Rc<ListModel>,
    body: view! {
        for it in vm.items {
            TextBlock { text: vm.title }
            TextBlock { text: vm.detail.label }
            TextBlock { text: format!("{}-{}", it.name, vm.title) }
        }
    },
}

#[elwindui::component]
impl OwnerRows {}

#[test]
fn rows_read_and_follow_owner_paths() {
    let vm = ListModel::new();
    vm.set_items(vec![item("a")]);
    let view = elwindui::new!(OwnerRows(vm: Rc::clone(&vm)));
    assert_eq!(texts(&*view), ["t", "d", "a-t"]);
    let old = vm.detail();
    keeping_rows(&*view, || {
        vm.set_title("T".to_string());
        old.set_label("D".to_string());
    });
    assert_eq!(texts(&*view), ["T", "D", "a-T"]);
    keeping_rows(&*view, || {
        let detail = Detail::new();
        detail.set_label("new".to_string());
        vm.set_detail(detail);
        old.set_label("stale".to_string());
    });
    assert_eq!(texts(&*view), ["T", "new", "a-T"]);
}

/// Shows what an `EnvironmentScope` in a row provides.
#[elwindui::component(inherits VerticalLayout)]
struct ScopedLabel {
    #[environment(for_row_scoped)]
    scoped: String,
    body: view! {
        TextBlock { text: scoped }
    },
}

#[elwindui::component]
impl ScopedLabel {}

#[elwindui::component(inherits VerticalLayout)]
struct AccentRows {
    #[environment(for_row_accent)]
    accent: String,
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = String::from("one"))]
    scope: String,
    body: view! {
        for it in items {
            TextBlock { text: format!("{}-{accent}", it.name) }
            VerticalLayout {
                EnvironmentScope {
                    for_row_scoped: scope,
                    ScopedLabel {}
                }
            }
        }
    },
}

#[elwindui::component]
impl AccentRows {}

#[test]
fn rows_read_and_follow_the_environment() {
    let view = AccentRows::new();
    assert_eq!(texts(&*view), ["a-plain", "one"]);
    keeping_rows(&*view, || {
        elwindui::core::environment::application_environment()
            .set::<ForRowAccent>("vivid".to_string());
        view.set_scope("two".to_string());
    });
    assert_eq!(texts(&*view), ["a-vivid", "two"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct LabelledBase {
    #[prop(default = String::from("base"))]
    label: String,
}

#[elwindui::component]
impl LabelledBase {}

#[elwindui::component(inherits crate::LabelledBase)]
struct InheritingRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    body: view! {
        for it in items {
            TextBlock { text: label }
            TextBlock { text: format!("{}:{label}", it.name) }
        }
    },
}

#[elwindui::component]
impl InheritingRows {}

#[test]
fn rows_read_and_follow_an_inherited_property() {
    let view = InheritingRows::new();
    assert_eq!(texts(&*view), ["base", "a:base"]);
    keeping_rows(&*view, || view.set_label("new".to_string()));
    assert_eq!(texts(&*view), ["new", "a:new"]);
}

#[elwindui::component(inherits Control)]
struct TemplatedRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = String::from("t"))]
    title: String,
    template: template_view!(|this: Self| {
        VerticalLayout {
            for it in this.items {
                TextBlock { text: this.title }
                TextBlock { text: format!("{}-{}", it.name, this.title) }
            }
        }
    }),
}

#[elwindui::component]
impl TemplatedRows {}

#[test]
fn template_rows_read_and_follow_the_templated_parent() {
    let view = TemplatedRows::new();
    elwindui::core::ui::layout_root(
        &(view.clone() as Rc<dyn UIElementExt>),
        elwindui::core::base::Size {
            width: 100.0,
            height: 100.0,
        },
    );
    assert_eq!(texts(&*view), ["t", "a-t"]);
    keeping_rows(&*view, || view.set_title("T".to_string()));
    assert_eq!(texts(&*view), ["T", "a-T"]);
    let (weak, item) = (Rc::downgrade(&view), view.items().remove(0));
    unmount_subtree(&(view.clone() as Rc<dyn UIElementExt>));
    drop(view);
    assert!(
        weak.upgrade().is_none(),
        "the rows kept the templated parent"
    );
    assert_eq!(Rc::strong_count(&item), 1);
}

#[elwindui::component(inherits VerticalLayout)]
struct ShadowRows {
    #[bindable]
    vm: Rc<ListModel>,
    #[prop(default = String::from("field"))]
    name: String,
    #[prop(default = Vec::new())]
    names: Vec<String>,
    body: view! {
        TextBlock { text: name }
        for name in names {
            TextBlock { text: name }
            TextBlock { text: format!("<{name}>") }
        }
        for vm in vm.items {
            TextBlock { text: vm.name }
        }
    },
}

#[elwindui::component]
impl ShadowRows {}

#[test]
fn an_item_wins_over_a_field_of_the_same_name() {
    let vm = ListModel::new();
    let a = item("a");
    vm.set_items(vec![Rc::clone(&a)]);
    let view = elwindui::new!(ShadowRows(vm: vm));
    view.set_names(vec!["n".to_string()]);
    assert_eq!(texts(&*view), ["field", "n", "<n>", "a"]);
    view.set_name("changed".to_string());
    a.set_name("A".to_string());
    assert_eq!(texts(&*view), ["changed", "n", "<n>", "A"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct NestedRows {
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = 1)]
    count: i32,
    body: view! {
        for it in items {
            VerticalLayout {
                for sub in it.subs {
                    TextBlock { text: format!("{}/{}/{count}", it.name, sub.name) }
                }
                for tag in it.tags {
                    TextBlock { text: format!("{}#{tag}#{count}", it.name) }
                }
            }
        }
    },
}

#[elwindui::component]
impl NestedRows {}

#[test]
fn nested_rows_read_and_follow_the_outer_item() {
    let view = NestedRows::new();
    let (a, x) = (item("a"), item("x"));
    a.set_subs(vec![Rc::clone(&x)]);
    a.set_tags(vec!["p".to_string()]);
    view.set_items(vec![Rc::clone(&a)]);
    assert_eq!(texts(&*view), ["a/x/1", "a#p#1"]);

    keeping_rows(&*view, || {
        x.set_name("X".to_string());
        a.set_name("A".to_string());
        view.set_count(2);
    });
    assert_eq!(texts(&*view), ["A/X/2", "A#p#2"]);

    a.set_subs(vec![Rc::clone(&x), item("y")]);
    a.set_tags(vec!["p".to_string(), "q".to_string()]);
    assert_eq!(texts(&*view), ["A/X/2", "A/y/2", "A#p#2", "A#q#2"]);
    x.set_name("z".to_string());
    assert_eq!(texts(&*view)[0], "A/z/2");
}

/// An item that can be neither compared nor cloned by a row.
struct Note {
    text: String,
}

impl Note {
    fn text(&self) -> String {
        self.text.clone()
    }
}

/// `Vec` getters clone the collection.
impl Clone for Note {
    fn clone(&self) -> Self {
        Note {
            text: self.text.clone(),
        }
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct PlainRows {
    #[prop(default = Vec::new())]
    names: Vec<String>,
    #[prop(default = Vec::new())]
    notes: Vec<Note>,
    #[prop(default = 1)]
    count: i32,
    #[prop(default = None)]
    page: Option<Rc<ListModel>>,
    #[computed(expr = count > 100)]
    many: bool,
    #[computed(expr = names.iter().rev().cloned().collect::<Vec<String>>())]
    reversed: Vec<String>,
    body: view! {
        if many {
            TextBlock { text: "many" }
        }
        for name in names {
            TextBlock {
                text: format!("{name}x{count}")
                on_tapped: |_event| { count += 1; }
            }
        }
        for note in notes {
            TextBlock { text: format!("{}x{count}", note.text) }
        }
        for name in reversed {
            TextBlock { text: format!("{name}-{count}") }
        }
        if let Some(open) = page {
            for tag in open.tags {
                TextBlock { text: format!("{tag}@{}@{count}", open.title) }
            }
        }
    },
}

#[elwindui::component]
impl PlainRows {}

#[test]
fn rows_of_items_without_identity_stay_while_their_collection_does() {
    let view = PlainRows::new();
    let page = ListModel::new();
    page.set_tags(vec!["p".to_string()]);
    view.set_page(Some(Rc::clone(&page)));
    view.set_names(vec!["a".to_string(), "b".to_string()]);
    view.set_notes(vec![Note {
        text: "n".to_string(),
    }]);
    assert_eq!(texts(&*view), ["ax1", "bx1", "nx1", "b-1", "a-1", "p@t@1"]);
    keeping_rows(&*view, || {
        view.set_count(3);
        page.set_title("T".to_string());
    });
    assert_eq!(texts(&*view), ["ax3", "bx3", "nx3", "b-3", "a-3", "p@T@3"]);
    // A handler refreshes the view after its body.
    keeping_rows(&*view, || tap(&blocks(&*view)[0]));
    assert_eq!(texts(&*view)[0], "ax4");

    // Another region changes, and rows after it move.
    let rows = blocks(&*view);
    view.set_count(200);
    assert_eq!(texts(&*view)[..2], ["many", "ax200"]);
    assert!(Rc::ptr_eq(&rows[0], &blocks(&*view)[1]));

    // The collections themselves, through every kind of dependency.
    view.set_count(1);
    view.set_names(vec!["c".to_string()]);
    page.set_tags(vec!["q".to_string(), "r".to_string()]);
    assert_eq!(texts(&*view), ["cx1", "nx1", "c-1", "q@T@1", "r@T@1"]);
    let other = ListModel::new();
    other.set_tags(vec!["s".to_string()]);
    view.set_page(Some(other));
    assert_eq!(texts(&*view)[3..], ["s@t@1"]);
    view.set_page(None);
    view.set_page(Some(page));
    view.set_count(2);
    assert_eq!(texts(&*view)[3..], ["q@T@2", "r@T@2"]);
}

fn tap(node: &Rc<dyn UIElementExt>) {
    elwindui::core::ui::dispatch_routed(
        node,
        "on_tapped",
        &elwindui::core::input::TappedEventArgs {
            position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
            modifiers: Default::default(),
        },
        &elwindui::core::input::RoutedEventArgs::default(),
    );
}

/// Counts evaluations of the row's value through `Display`.
#[derive(Clone, PartialEq)]
pub struct Probe(Rc<Cell<usize>>);

impl std::fmt::Display for Probe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.set(self.0.get() + 1);
        f.write_str("p")
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct ProbeRows {
    #[param]
    probe: Probe,
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = 0)]
    count: i32,
    #[prop(default = 0)]
    other: i32,
    body: view! {
        for it in items {
            TextBlock { text: format!("{}{probe}{count}", it.name) }
            TextBlock { text: format!("{other}") }
        }
    },
}

#[elwindui::component]
impl ProbeRows {}

#[test]
fn a_change_reaches_only_what_reads_it_and_only_live_rows() {
    let evaluations = Rc::new(Cell::new(0));
    let view = elwindui::new!(ProbeRows(probe: Probe(Rc::clone(&evaluations))));
    let (a, b) = (item("a"), item("b"));
    view.set_items(vec![Rc::clone(&a), Rc::clone(&b)]);

    evaluations.set(0);
    view.set_other(1);
    assert_eq!(evaluations.get(), 0, "an unrelated change");
    view.set_count(1);
    assert_eq!(evaluations.get(), 2, "one evaluation per row");

    // The removed row's subscriptions, its hold on the item included, end with it.
    let held = Rc::strong_count(&b);
    view.set_items(vec![Rc::clone(&a)]);
    assert!(Rc::strong_count(&b) < held);
    assert_eq!(Rc::strong_count(&b), 1);
    evaluations.set(0);
    view.set_count(2);
    b.set_name("B".to_string());
    assert_eq!(evaluations.get(), 1);

    // No cycle: rows never keep the component.
    let weak = Rc::downgrade(&view);
    drop(view);
    assert!(weak.upgrade().is_none(), "the rows kept the component");
    assert_eq!(Rc::strong_count(&a), 1);
    evaluations.set(0);
    a.set_name("late".to_string());
    assert_eq!(evaluations.get(), 0);
}

/// Built from constructor inputs that come from outside the row.
#[elwindui::component(inherits VerticalLayout)]
struct Tag {
    #[param]
    fixed: String,
    #[bindable]
    page: Rc<ListModel>,
    #[prop(default = String::new())]
    live: String,
    body: view! {
        TextBlock { text: format!("{fixed}|{live}|{}", page.title) }
    },
}

#[elwindui::component]
impl Tag {}

#[elwindui::component(inherits VerticalLayout)]
struct ConstructorRows {
    #[bindable]
    vm: Rc<ListModel>,
    #[prop(default = String::from("one"))]
    label: String,
    #[prop(default = false)]
    shown: bool,
    body: view! {
        if shown {
            VerticalLayout {
                for it in vm.items {
                    Tag { fixed: label, page: vm, live: label }
                }
            }
        } else {
            TextBlock { text: "off" }
        }
    },
}

#[elwindui::component]
impl ConstructorRows {}

#[test]
fn rows_in_a_branch_pass_outside_values_to_constructors() {
    let vm = ListModel::new();
    vm.set_items(vec![item("a")]);
    let view = elwindui::new!(ConstructorRows(vm: Rc::clone(&vm)));
    assert_eq!(texts(&*view), ["off"]);
    view.set_label("two".to_string());
    view.set_shown(true);
    assert_eq!(texts(&*view), ["two|two|t"]);
    keeping_rows(&*view, || {
        view.set_label("three".to_string());
        vm.set_title("T".to_string());
    });
    // A `#[param]` keeps the value the row was built with.
    assert_eq!(texts(&*view), ["two|three|T"]);
    view.set_shown(false);
    view.set_label("four".to_string());
    view.set_shown(true);
    assert_eq!(texts(&*view), ["four|four|T"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct BoundRows {
    #[prop(default = None)]
    page: Option<Rc<ListModel>>,
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    body: view! {
        if let Some(open) = page {
            for it in items {
                TextBlock { text: open.title }
                TextBlock { text: format!("{}-{}", it.name, open.detail.label) }
            }
        } else {
            TextBlock { text: "none" }
        }
    },
}

#[elwindui::component]
impl BoundRows {}

#[test]
fn rows_read_and_follow_a_branch_binding() {
    let view = BoundRows::new();
    assert_eq!(texts(&*view), ["none"]);
    let (first, second) = (ListModel::new(), ListModel::new());
    second.set_title("second".to_string());
    view.set_page(Some(Rc::clone(&first)));
    assert_eq!(texts(&*view), ["t", "a-d"]);
    keeping_rows(&*view, || {
        first.set_title("T".to_string());
        first.detail().set_label("D".to_string());
    });
    assert_eq!(texts(&*view), ["T", "a-D"]);
    view.set_page(Some(Rc::clone(&second)));
    first.set_title("stale".to_string());
    assert_eq!(texts(&*view), ["second", "a-d"]);
    view.set_page(None);
    second.set_title("late".to_string());
    assert_eq!(texts(&*view), ["none"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct HandlerRows {
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[state(default = 0)]
    taps: i32,
    body: view! {
        for it in items {
            VerticalLayout {
                for sub in it.subs {
                    TextBlock {
                        text: format!("{}{taps}", sub.name)
                        on_tapped: |_event| { taps += 1; }
                    }
                }
                for it in it.subs {
                    TextBlock { text: it.name }
                }
            }
        }
    },
}

#[elwindui::component]
impl HandlerRows {}

#[test]
fn a_nested_row_follows_its_own_handler_and_an_inner_item_hides_an_outer_one() {
    let view = HandlerRows::new();
    let (a, x) = (item("a"), item("x"));
    a.set_subs(vec![Rc::clone(&x)]);
    view.set_items(vec![a]);
    assert_eq!(texts(&*view), ["x0", "x"]);
    let row = blocks(&*view).remove(0);
    tap(&row);
    assert_eq!(texts(&*view), ["x1", "x"]);
    x.set_name("X".to_string());
    assert_eq!(texts(&*view), ["X1", "X"]);
}

/// An item without identity, whose own collection has one.
#[derive(Clone, Default)]
struct Group {
    name: String,
    items: Vec<Rc<Item>>,
}

impl Group {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn items(&self) -> Vec<Rc<Item>> {
        self.items.clone()
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct GroupRows {
    #[prop(default = Vec::new())]
    groups: Vec<Group>,
    #[prop(default = 1)]
    count: i32,
    body: view! {
        for group in groups {
            VerticalLayout {
                for it in group.items {
                    TextBlock { text: format!("{}/{}/{count}", group.name, it.name) }
                    TextBlock { text: format!("{}/{count}", it.name) }
                }
            }
        }
    },
}

#[elwindui::component]
impl GroupRows {}

#[test]
fn nested_rows_follow_under_an_outer_item_without_identity() {
    let view = GroupRows::new();
    view.set_groups(vec![Group {
        name: "g".to_string(),
        items: vec![item("x")],
    }]);
    assert_eq!(texts(&*view), ["g/x/1", "x/1"]);
    keeping_rows(&*view, || view.set_count(2));
    assert_eq!(texts(&*view), ["g/x/2", "x/2"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct PopupRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = 1)]
    count: i32,
    #[bindable]
    vm: Rc<ListModel>,
    body: view! {
        TextBlock {
            text: "target"
            context_popup: view! {
                VerticalLayout {
                    for it in items {
                        TextBlock { text: format!("{}{count}{}", it.name, vm.title) }
                    }
                    for tag in vm.tags {
                        TextBlock { text: format!("{tag}{count}") }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl PopupRows {}

#[test]
fn rows_of_a_deferred_view_read_and_follow_the_component() {
    let vm = ListModel::new();
    vm.set_tags(vec!["p".to_string()]);
    let view = elwindui::new!(PopupRows(vm: Rc::clone(&vm)));
    let target = blocks(&*view).remove(0);
    let factory = target.context_popup().expect("a popup");
    let owner = Rc::downgrade(&target);
    let root = factory
        .build(elwindui::core::ui::ViewBuildContext {
            owner,
            environment: elwindui::core::environment::application_environment(),
        })
        .expect("the popup is built");
    assert_eq!(texts(&*root), ["a1t", "p1"]);
    let a = view.items().remove(0);
    keeping_rows(&*root, || {
        view.set_count(2);
        vm.set_title("T".to_string());
        a.set_name("A".to_string());
    });
    assert_eq!(texts(&*root), ["A2T", "p2"]);
    vm.set_tags(vec!["q".to_string(), "r".to_string()]);
    view.set_items(vec![item("b"), a]);
    assert_eq!(texts(&*root), ["b2T", "A2T", "q2", "r2"]);
    let weak = Rc::downgrade(&view);
    drop((target, view));
    assert!(
        weak.upgrade().is_none(),
        "the popup's rows kept the component"
    );
}

#[elwindui::component(inherits Window)]
struct WindowRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = 1)]
    count: i32,
    body: view! {
        VerticalLayout {
            for it in items {
                TextBlock { text: format!("{}{count}", it.name) }
            }
        }
    },
}

#[elwindui::component]
impl WindowRows {}

/// Type-checked only: a native window needs the main thread.
#[allow(dead_code)]
fn window_rows() {
    WindowRows::new().set_count(2);
}

#[elwindui::component(inherits VerticalLayout)]
struct BaseRows {
    #[prop(default = vec![item("b")])]
    items: Vec<Rc<Item>>,
    #[prop(default = 1)]
    count: i32,
    body: view! {
        for it in items {
            TextBlock { text: format!("{}={count}", it.name) }
        }
    },
}

#[elwindui::component]
impl BaseRows {}

#[elwindui::component(inherits crate::BaseRows)]
struct DerivedRows {
    #[prop(default = vec![item("d")])]
    extra: Vec<Rc<Item>>,
    body: view! {
        for it in extra {
            TextBlock { text: format!("{}={count}", it.name) }
        }
    },
}

#[elwindui::component]
impl DerivedRows {}

/// The type of an inherited collection is not known when the view is generated.
#[elwindui::component(inherits crate::BaseRows)]
struct InheritedCollectionRows {
    #[prop(default = 1)]
    more: i32,
    body: view! {
        for it in items {
            TextBlock { text: it.name }
            TextBlock { text: format!("{}+{more}", it.name) }
        }
    },
}

#[elwindui::component]
impl InheritedCollectionRows {}

#[test]
fn rows_of_a_collection_of_unknown_type_follow_their_items_and_stay() {
    let view = InheritedCollectionRows::new();
    let a = item("a");
    view.set_items(vec![Rc::clone(&a)]);
    assert_eq!(texts(&*view), ["a=1", "a", "a+1"]);
    keeping_rows(&*view, || {
        view.set_more(2);
        view.set_count(3);
        a.set_name("A".to_string());
    });
    assert_eq!(texts(&*view), ["A=3", "A", "A+2"]);
    view.set_items(Vec::new());
    assert!(texts(&*view).is_empty());
    assert_eq!(Rc::strong_count(&a), 1);
}

#[test]
fn rows_of_a_derived_view_and_of_its_base_follow_the_same_property() {
    let view = DerivedRows::new();
    assert_eq!(texts(&*view), ["b=1", "d=1"]);
    keeping_rows(&*view, || view.set_count(5));
    assert_eq!(texts(&*view), ["b=5", "d=5"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct NestedProbeRows {
    #[param]
    probe: Probe,
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = 0)]
    count: i32,
    #[prop(default = 0)]
    other: i32,
    body: view! {
        for it in items {
            TextBlock { text: format!("{}{probe}", it.name) }
            TextBlock { text: format!("{}{other}", it.tags.len()) }
            VerticalLayout {
                for sub in it.subs {
                    TextBlock { text: format!("{}{probe}{}{count}", it.name, sub.name) }
                }
                for tag in it.tags {
                    TextBlock { text: format!("{tag}{probe}{}{count}", it.name) }
                }
            }
        }
    },
}

#[elwindui::component]
impl NestedProbeRows {}

/// The changes that concern none, and each of the probed values of a view of `a` (with `x` below
/// it) as `[a.name, x.name, count]`.
fn check_evaluations(
    evaluations: &Cell<usize>,
    root: &dyn UIElementExt,
    [a, x]: [&Rc<Item>; 2],
    set: [&dyn Fn(i32); 2],
    expected: [usize; 3],
) {
    let evaluated = |change: &dyn Fn()| {
        evaluations.set(0);
        keeping_rows(root, change);
        evaluations.get()
    };
    let [set_count, set_other] = set;
    assert_eq!(evaluated(&|| set_other(1)), 0, "an unrelated value");
    assert_eq!(evaluated(&|| x.set_tags(vec!["z".into()])), 0, "inner item");
    assert_eq!(evaluated(&|| a.set_note("n".into())), 0, "outer item");
    let related = [
        evaluated(&|| a.set_name("A".into())),
        evaluated(&|| x.set_name("X".into())),
        evaluated(&|| set_count(1)),
    ];
    assert_eq!(related, expected);
}

#[test]
fn a_change_of_an_item_reaches_only_the_expressions_that_read_the_property() {
    let evaluations = Rc::new(Cell::new(0));
    let view = elwindui::new!(NestedProbeRows(probe: Probe(Rc::clone(&evaluations))));
    let (a, x) = (item("a"), item("x"));
    a.set_subs(vec![Rc::clone(&x)]);
    a.set_tags(vec!["p".to_string()]);
    view.set_items(vec![Rc::clone(&a)]);
    check_evaluations(
        &evaluations,
        &*view,
        [&a, &x],
        [&|n| view.set_count(n), &|n| view.set_other(n)],
        [3, 1, 2],
    );
    assert_eq!(texts(&*view), ["Ap", "11", "ApX1", "ppA1"]);
}

#[elwindui::component(inherits Control)]
struct TemplatedProbeRows {
    #[param]
    probe: Probe,
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = Vec::new())]
    names: Vec<String>,
    #[prop(default = None)]
    page: Option<Rc<ListModel>>,
    #[bindable]
    vm: Rc<ListModel>,
    #[prop(default = 0)]
    count: i32,
    #[prop(default = 0)]
    other: i32,
    template: template_view!(|this: Self| {
        VerticalLayout {
            TextBlock { text: format!("{}", this.other) }
            for it in this.items {
                VerticalLayout {
                    for sub in it.subs {
                        TextBlock {
                            text: format!("{}{}{}{}", it.name, this.probe, sub.name, this.count)
                        }
                    }
                }
            }
            for name in this.names {
                TextBlock { text: format!("{name}{}{}", this.count, this.vm.title) }
            }
            for tag in this.vm.tags {
                TextBlock { text: format!("{tag}") }
            }
            if let Some(open) = this.page {
                for tag in open.tags {
                    TextBlock { text: format!("{tag}{}", open.title) }
                }
            }
        }
    }),
}

#[elwindui::component]
impl TemplatedProbeRows {}

#[test]
fn a_template_updates_only_the_row_values_a_change_concerns() {
    let evaluations = Rc::new(Cell::new(0));
    let vm = ListModel::new();
    vm.set_tags(vec!["v".to_string()]);
    let view = elwindui::new!(
        TemplatedProbeRows(probe: Probe(Rc::clone(&evaluations)), vm: Rc::clone(&vm))
    );
    let (a, x) = (item("a"), item("x"));
    a.set_subs(vec![Rc::clone(&x)]);
    view.set_items(vec![Rc::clone(&a)]);
    view.set_names(vec!["n".to_string()]);
    let page = ListModel::new();
    page.set_tags(vec!["g".to_string()]);
    view.set_page(Some(Rc::clone(&page)));
    elwindui::core::ui::layout_root(
        &(view.clone() as Rc<dyn UIElementExt>),
        elwindui::core::base::Size {
            width: 100.0,
            height: 100.0,
        },
    );
    assert_eq!(texts(&*view), ["0", "apx0", "n0t", "v", "gt"]);
    check_evaluations(
        &evaluations,
        &*view,
        [&a, &x],
        [&|n| view.set_count(n), &|n| view.set_other(n)],
        [1, 1, 1],
    );
    evaluations.set(0);
    keeping_rows(&*view, || {
        vm.set_title("T".to_string());
        page.set_title("G".to_string());
    });
    assert_eq!(evaluations.get(), 0);
    assert_eq!(texts(&*view), ["1", "ApX1", "n1T", "v", "gG"]);

    view.set_names(vec!["m".to_string()]);
    vm.set_tags(vec!["w".to_string()]);
    page.set_tags(vec!["h".to_string()]);
    assert_eq!(texts(&*view), ["1", "ApX1", "m1T", "w", "hG"]);
    view.set_page(None);
    let other = ListModel::new();
    other.set_tags(vec!["i".to_string()]);
    view.set_page(Some(other));
    assert_eq!(texts(&*view)[4..], ["it"]);
}

#[elwindui::component(inherits Control)]
struct TemplatedBase {
    #[prop(default = 0)]
    shown: i32,
    #[prop(default = 0)]
    hidden: i32,
    template: template_view!(|this: Self| { VerticalLayout {} }),
}

#[elwindui::component]
impl TemplatedBase {}

#[elwindui::component(inherits crate::TemplatedBase)]
struct TemplatedDerived {
    #[param]
    probe: Probe,
    #[prop(default = ListModel::new())]
    own: Rc<ListModel>,
    #[prop(default = vec!["n".to_string()])]
    names: Vec<String>,
    template: template_view!(|this: Self| {
        VerticalLayout {
            for name in this.names {
                TextBlock { text: format!("{name}{}{}", this.probe, this.shown) }
                TextBlock { text: format!("{}{}", this.probe, this.own.detail.label) }
            }
        }
    }),
}

#[elwindui::component]
impl TemplatedDerived {}

#[test]
fn a_template_follows_an_inherited_property_and_a_replaced_owner() {
    let evaluations = Rc::new(Cell::new(0));
    let view = elwindui::new!(TemplatedDerived(probe: Probe(Rc::clone(&evaluations))));
    elwindui::core::ui::layout_root(
        &(view.clone() as Rc<dyn UIElementExt>),
        elwindui::core::base::Size {
            width: 100.0,
            height: 100.0,
        },
    );
    assert_eq!(texts(&*view), ["np0", "pd"]);
    evaluations.set(0);
    view.set_hidden(1);
    view.own().set_title("unread".to_string());
    assert_eq!(evaluations.get(), 0);
    keeping_rows(&*view, || view.set_shown(1));
    assert_eq!(evaluations.replace(0), 1);
    let old = view.own();
    let model = ListModel::new();
    model.detail().set_label("e".to_string());
    keeping_rows(&*view, || view.set_own(Rc::clone(&model)));
    assert_eq!(evaluations.replace(0), 1);
    assert_eq!(texts(&*view), ["np1", "pe"]);
    old.detail().set_label("stale".to_string());
    assert_eq!(evaluations.get(), 0);
    keeping_rows(&*view, || model.detail().set_label("f".to_string()));
    assert_eq!(texts(&*view), ["np1", "pf"]);
}

#[elwindui::component(inherits VerticalLayout)]
struct PlainBindingRows {
    #[param]
    probe: Probe,
    #[prop(default = None)]
    label: Option<String>,
    #[prop(default = None)]
    tags: Option<Vec<String>>,
    #[prop(default = None)]
    page: Option<Rc<ListModel>>,
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = 0)]
    other: i32,
    body: view! {
        TextBlock { text: format!("{other}") }
        if let Some(shown) = label {
            for it in items {
                TextBlock { text: format!("{}{shown}{probe}", it.name) }
            }
            if let Some(open) = page {
                for label in open.tags {
                    TextBlock { text: format!("{label}{shown}{}{probe}", open.title) }
                }
            }
        }
        if let Some(list) = tags {
            for tag in list {
                TextBlock { text: format!("{tag}{probe}") }
            }
        }
        TextBlock {
            text: "target"
            context_popup: view! {
                VerticalLayout {
                    if let Some(shown) = label {
                        for it in items {
                            TextBlock { text: format!("{}{shown}{probe}", it.name) }
                        }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl PlainBindingRows {}

#[elwindui::component(inherits Control)]
struct TemplatedPlainBindingRows {
    #[param]
    probe: Probe,
    #[prop(default = None)]
    label: Option<String>,
    #[prop(default = None)]
    tags: Option<Vec<String>>,
    #[prop(default = None)]
    page: Option<Rc<ListModel>>,
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = 0)]
    other: i32,
    template: template_view!(|this: Self| {
        VerticalLayout {
            TextBlock { text: format!("{}", this.other) }
            if let Some(shown) = this.label {
                for it in this.items {
                    TextBlock { text: format!("{}{shown}{}", it.name, this.probe) }
                }
                if let Some(open) = this.page {
                    for label in open.tags {
                        TextBlock { text: format!("{label}{shown}{}{}", open.title, this.probe) }
                    }
                }
            }
            if let Some(list) = this.tags {
                for tag in list {
                    TextBlock { text: format!("{tag}{}", this.probe) }
                }
            }
        }
    }),
}

#[elwindui::component]
impl TemplatedPlainBindingRows {}

/// A plain arm binding has no identity to compare, so only its subject tells whether it changed.
/// `$also` is a second view that shows the rows of the first `for`.
macro_rules! check_plain_binding {
    ($view:expr, $evaluations:expr, $root:expr, $also:expr) => {{
        let (view, evaluations) = (&$view, &$evaluations);
        let root: &dyn UIElementExt = $root;
        let also: Option<&dyn UIElementExt> = $also;
        let evaluated = |change: &dyn Fn()| {
            evaluations.set(0);
            keeping_rows(root, || match also {
                Some(also) => keeping_rows(also, change),
                None => change(),
            });
            evaluations.get()
        };
        let popup = usize::from(also.is_some());
        let page = view.page().expect("a page");
        assert_eq!(evaluated(&|| view.set_other(1)), 0, "an unrelated change");
        assert_eq!(evaluated(&|| page.set_items(vec![item("z")])), 0);
        assert_eq!(texts(root)[..4], ["1", "axp", "gxtp", "np"]);
        assert_eq!(evaluated(&|| view.set_label(Some("y".into()))), 2 + popup);
        assert_eq!(evaluated(&|| page.set_title("T".into())), 1);
        assert_eq!(texts(root)[..4], ["1", "ayp", "gyTp", "np"]);
        if let Some(also) = also {
            assert_eq!(texts(also), ["ayp"]);
        }

        // Another owner, and collections reached through a binding.
        let other = ListModel::new();
        other.set_tags(vec!["h".to_string()]);
        view.set_page(Some(Rc::clone(&other)));
        view.set_tags(Some(vec!["m".to_string()]));
        assert_eq!(texts(root)[..4], ["1", "ayp", "hytp", "mp"]);
        assert_eq!(evaluated(&|| page.set_title("stale".into())), 0);
        assert_eq!(evaluated(&|| other.set_title("U".into())), 1);
        view.set_label(None);
        view.set_label(Some("w".to_string()));
        assert_eq!(texts(root)[..4], ["1", "awp", "hwUp", "mp"]);
        assert_eq!(evaluated(&|| view.set_other(2)), 0);
    }};
}

fn page_with_tag() -> Rc<ListModel> {
    let page = ListModel::new();
    page.set_tags(vec!["g".to_string()]);
    page
}

#[test]
fn a_plain_binding_updates_rows_only_when_its_subject_changes() {
    let evaluations = Rc::new(Cell::new(0));
    let view = elwindui::new!(PlainBindingRows(probe: Probe(Rc::clone(&evaluations))));
    view.set_label(Some("x".to_string()));
    view.set_tags(Some(vec!["n".to_string()]));
    view.set_page(Some(page_with_tag()));
    view.set_items(vec![item("a")]);
    let target = blocks(&*view).pop().expect("the popup's target");
    let popup = target
        .context_popup()
        .expect("a popup")
        .build(elwindui::core::ui::ViewBuildContext {
            owner: Rc::downgrade(&target),
            environment: elwindui::core::environment::application_environment(),
        })
        .expect("the popup is built");
    assert_eq!(texts(&*popup), ["axp"]);
    check_plain_binding!(view, evaluations, &*view, Some(&*popup));
}

#[test]
fn a_plain_binding_in_a_template_updates_rows_only_when_its_subject_changes() {
    let evaluations = Rc::new(Cell::new(0));
    let view = elwindui::new!(TemplatedPlainBindingRows(probe: Probe(Rc::clone(&evaluations))));
    view.set_label(Some("x".to_string()));
    view.set_tags(Some(vec!["n".to_string()]));
    view.set_page(Some(page_with_tag()));
    view.set_items(vec![item("a")]);
    elwindui::core::ui::layout_root(
        &(view.clone() as Rc<dyn UIElementExt>),
        elwindui::core::base::Size {
            width: 100.0,
            height: 100.0,
        },
    );
    check_plain_binding!(view, evaluations, &*view, None);
}
