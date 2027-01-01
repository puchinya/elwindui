//! Issue #468: what a `for` row may contain — the fields of a plain struct, `EnvironmentScope`,
//! and `if` / `match` / `if let` both directly in the body and inside an element of the row.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::RefCell;
use std::rc::Rc;

use elwindui::component;
use elwindui::core::ui::{TextBlock, UIElementExt, unmount_subtree};

thread_local! {
    static MOUNTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(entry: String) {
    MOUNTED.with(|log| log.borrow_mut().push(entry));
}

fn logged() -> Vec<String> {
    MOUNTED.with(|log| log.take())
}

/// A leaf that tells when it enters and leaves the tree.
#[component(inherits VerticalLayout)]
struct Probe {
    #[prop(default = String::new())]
    label: String,
    body: view! {
        on_mount { log(format!("+{label}")); }
        on_unmount { log(format!("-{label}")); }
        TextBlock { text: label }
    },
}

#[component]
impl Probe {}

fn collect(node: &Rc<dyn UIElementExt>, out: &mut Vec<Rc<dyn UIElementExt>>) {
    if node.as_any().is::<TextBlock>() || node.as_any().is::<Probe>() {
        out.push(Rc::clone(node));
        return;
    }
    for child in node.visual_children() {
        collect(&child, out);
    }
}

fn leaves(root: &dyn UIElementExt) -> Vec<Rc<dyn UIElementExt>> {
    let mut out = Vec::new();
    for child in root.visual_children() {
        collect(&child, &mut out);
    }
    out
}

fn text(node: &Rc<dyn UIElementExt>) -> String {
    if let Some(block) = node.as_any().downcast_ref::<TextBlock>() {
        return block.text.borrow().clone();
    }
    node.as_any().downcast_ref::<Probe>().unwrap().label()
}

fn texts(root: &dyn UIElementExt) -> Vec<String> {
    leaves(root).iter().map(text).collect()
}

/// Runs `change` and returns the texts of the leaves that are not the same elements any more.
fn rebuilt(root: &dyn UIElementExt, change: impl FnOnce()) -> Vec<String> {
    let before = leaves(root);
    change();
    leaves(root)
        .iter()
        .filter(|leaf| !before.iter().any(|old| Rc::ptr_eq(old, leaf)))
        .map(text)
        .collect()
}

#[elwindui::dsl_struct]
#[derive(Clone, Default)]
struct Plain {
    name: String,
    count: i32,
    note: Option<String>,
}

fn plain(name: &str, count: i32) -> Plain {
    Plain {
        name: name.to_string(),
        count,
        note: (count > 1).then(|| format!("{name}!")),
    }
}

#[elwindui::dsl_enum]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Kind {
    #[default]
    First,
    Second,
    Third,
}

#[elwindui::viewmodel]
mod item_model {
    use super::Kind;
    use std::rc::Rc;
    pub struct Item {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = false)]
        open: bool,
        #[observable(default = 0)]
        count: i32,
        #[observable(default = Kind::First)]
        kind: Kind,
        #[observable(default = None)]
        child: Option<Rc<Item>>,
        #[observable(default = None)]
        note: Option<String>,
        #[observable(default = Vec::new())]
        tags: Vec<String>,
        #[observable(default = Vec::new())]
        items: Vec<Rc<Item>>,
    }
}

fn item(name: &str) -> Rc<Item> {
    let item = Item::new();
    item.set_name(name.to_string());
    item
}

fn tree(names: &[&str]) -> (Rc<Item>, Vec<Rc<Item>>) {
    let items: Vec<_> = names.iter().map(|name| item(name)).collect();
    let root = Item::new();
    root.set_items(items.clone());
    (root, items)
}

// --- Plain structs -----------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct PlainRows {
    #[prop(default = Vec::new())]
    rows: Vec<Plain>,
    #[prop(default = 1)]
    limit: i32,
    body: view! {
        for row in rows {
            TextBlock { text: row.name }
            if row.count > limit { TextBlock { text: format!("{}>{limit}", row.count) } }
            if let Some(note) = row.note { TextBlock { text: note } }
        }
    },
}

#[component]
impl PlainRows {}

#[test]
fn a_row_reads_the_fields_of_a_plain_struct() {
    let view = PlainRows::new();
    view.set_rows(vec![plain("a", 1), plain("b", 2)]);
    assert_eq!(texts(&*view), ["a", "b", "2>1", "b!"]);
    let new = rebuilt(&*view, || view.set_limit(0));
    assert_eq!(texts(&*view), ["a", "1>0", "b", "2>0", "b!"]);
    assert_eq!(new, ["1>0"]);
    let new = rebuilt(&*view, || view.set_limit(5));
    assert_eq!(texts(&*view), ["a", "b", "b!"]);
    assert!(new.is_empty());
}

/// The rows are structs of another crate, in a popup the view builds later.
#[component(inherits VerticalLayout)]
struct ExternalRows {
    #[prop(default = Vec::new())]
    rows: Vec<elwindui_external_component_fixture::ExternalRow>,
    #[prop(default = true)]
    enabled: bool,
    body: view! {
        TextBlock {
            text: "anchor"
            context_popup: view! { VerticalLayout {
                for row in rows {
                    TextBlock { text: row.name }
                    if row.open && enabled { TextBlock { text: format!("{}!", row.name) } }
                }
            } }
        }
    },
}

#[component]
impl ExternalRows {}

#[test]
fn rows_of_a_deferred_view_read_a_struct_of_another_crate() {
    let view = ExternalRows::new();
    let row = |name: &str, open| elwindui_external_component_fixture::ExternalRow {
        name: name.to_string(),
        open,
    };
    view.set_rows(vec![row("a", true), row("b", false)]);
    let anchor = view.visual_children()[0].clone();
    let factory = anchor.context_popup().expect("the popup is declared");
    let popup = factory
        .build(elwindui::core::ui::ViewBuildContext {
            owner: Rc::downgrade(&anchor),
            environment: elwindui::core::environment::EnvironmentContext::root(),
        })
        .expect("the owner is alive");
    assert_eq!(texts(&*popup), ["a", "a!", "b"]);
    view.set_enabled(false);
    assert_eq!(texts(&*popup), ["a", "b"]);
    view.set_enabled(true);
    view.set_rows(vec![row("c", true)]);
    assert_eq!(texts(&*popup), ["c", "c!"]);
}

// --- Directly in the body ----------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Direct {
    #[bindable]
    vm: Rc<Item>,
    #[prop(default = false)]
    all: bool,
    body: view! {
        TextBlock { text: "first" }
        if all { TextBlock { text: "all" } }
        for item in vm.items {
            Probe { label: item.name }
            if item.open || all {
                Probe { label: format!("{}.open", item.name) }
                Probe { label: format!("{}:{}", item.name, item.count) }
            }
            match item.kind {
                Kind::First => {}
                Kind::Second => Probe { label: format!("{}.second", item.name) },
                Kind::Third => {
                    Probe { label: "third" }
                    Probe { label: vm.name }
                }
            }
        }
        TextBlock { text: "last" }
    },
}

#[component]
impl Direct {}

#[test]
fn a_branch_in_the_body_changes_only_its_own_elements() {
    let (vm, items) = tree(&["a", "b", "c"]);
    let view = Direct::new(Rc::clone(&vm));
    assert_eq!(texts(&*view), ["first", "a", "b", "c", "last"]);
    logged();

    let new = rebuilt(&*view, || items[1].set_open(true));
    assert_eq!(
        texts(&*view),
        ["first", "a", "b", "b.open", "b:0", "c", "last"]
    );
    assert_eq!(new, ["b.open", "b:0"]);

    let new = rebuilt(&*view, || items[1].set_count(3));
    assert!(new.is_empty(), "the arm is kept: {new:?}");
    assert_eq!(texts(&*view)[4], "b:3");

    items[0].set_kind(Kind::Third);
    items[2].set_kind(Kind::Second);
    vm.set_name("vm".to_string());
    assert_eq!(
        texts(&*view),
        [
            "first", "a", "third", "vm", "b", "b.open", "b:3", "c", "c.second", "last"
        ]
    );

    logged();
    let new = rebuilt(&*view, || items[1].set_open(false));
    assert!(new.is_empty());
    let mut entries = logged();
    entries.sort();
    assert_eq!(entries, ["-b.open", "-b:3"]);
    assert_eq!(
        texts(&*view),
        ["first", "a", "third", "vm", "b", "c", "c.second", "last"]
    );
}

#[test]
fn a_branch_follows_the_component_for_every_row() {
    let (vm, items) = tree(&["a", "b"]);
    let view = Direct::new(vm);
    items[0].set_open(true);
    let new = rebuilt(&*view, || view.set_all(true));
    assert_eq!(
        texts(&*view),
        [
            "first", "all", "a", "a.open", "a:0", "b", "b.open", "b:0", "last"
        ]
    );
    assert_eq!(new, ["all", "b.open", "b:0"]);
    view.set_all(false);
    assert_eq!(texts(&*view), ["first", "a", "a.open", "a:0", "b", "last"]);
}

#[test]
fn rows_move_with_their_branches() {
    let (vm, items) = tree(&["a", "b", "c"]);
    items[1].set_open(true);
    let view = Direct::new(Rc::clone(&vm));
    logged();
    let d = item("d");
    d.set_open(true);
    let new = rebuilt(&*view, || {
        vm.set_items(vec![items[2].clone(), d.clone(), items[1].clone()])
    });
    assert_eq!(
        texts(&*view),
        [
            "first", "c", "d", "d.open", "d:0", "b", "b.open", "b:0", "last"
        ]
    );
    assert_eq!(new, ["d", "d.open", "d:0"]);
    let mut entries = logged();
    entries.sort();
    assert_eq!(entries, ["+d", "+d.open", "+d:0", "-a"]);

    // A row that left observes nothing.
    items[0].set_open(true);
    items[2].set_open(true);
    assert_eq!(
        texts(&*view),
        [
            "first", "c", "c.open", "c:0", "d", "d.open", "d:0", "b", "b.open", "b:0", "last"
        ]
    );
    assert_eq!(Rc::strong_count(&items[0]), 1);
}

#[test]
fn nothing_is_kept_after_unmount() {
    let (vm, items) = tree(&["a"]);
    items[0].set_open(true);
    let view = Direct::new(Rc::clone(&vm));
    logged();
    unmount_subtree(&(view.clone() as Rc<dyn UIElementExt>));
    let mut entries = logged();
    entries.sort();
    assert_eq!(entries, ["-a", "-a.open", "-a:0"]);
    items[0].set_open(false);
    items[0].set_open(true);
    assert!(logged().is_empty());
    let weak = Rc::downgrade(&view);
    drop(view);
    assert!(weak.upgrade().is_none());
}

// --- Inside an element of the row ---------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Inside {
    #[bindable]
    vm: Rc<Item>,
    #[prop(default = 0)]
    limit: i32,
    body: view! {
        for item in vm.items {
            VerticalLayout {
                TextBlock { text: item.name }
                if item.count > limit {
                    TextBlock { text: format!("{}>{}", item.count, limit) }
                    for tag in item.tags {
                        TextBlock { text: format!("{}#{tag}", item.name) }
                        if tag == "x" { TextBlock { text: vm.name } }
                    }
                    TextBlock { text: "end" }
                } else if item.open {
                    TextBlock { text: "open" }
                }
                if let Some(child) = item.child {
                    TextBlock { text: child.name }
                    if child.open { TextBlock { text: format!("{}.{}", item.name, child.name) } }
                }
                TextBlock { text: "after" }
            }
        }
    },
}

#[component]
impl Inside {}

#[test]
fn a_branch_inside_an_element_of_a_row() {
    let (vm, items) = tree(&["a", "b"]);
    vm.set_name("vm".to_string());
    let view = Inside::new(Rc::clone(&vm));
    assert_eq!(texts(&*view), ["a", "after", "b", "after"]);

    items[0].set_tags(vec!["x".to_string(), "y".to_string()]);
    let new = rebuilt(&*view, || items[0].set_count(1));
    assert_eq!(
        texts(&*view),
        ["a", "1>0", "a#x", "vm", "a#y", "end", "after", "b", "after"]
    );
    assert_eq!(new, ["1>0", "a#x", "vm", "a#y", "end"]);

    let new = rebuilt(&*view, || {
        items[0].set_count(2);
        vm.set_name("other".to_string());
        items[0].set_name("A".to_string());
    });
    assert!(new.is_empty(), "{new:?}");
    assert_eq!(
        texts(&*view),
        [
            "A", "2>0", "A#x", "other", "A#y", "end", "after", "b", "after"
        ]
    );

    items[0].set_tags(vec!["y".to_string(), "x".to_string()]);
    assert_eq!(
        texts(&*view)[..7],
        ["A", "2>0", "A#y", "A#x", "other", "end", "after"]
    );

    items[0].set_open(true);
    view.set_limit(2);
    assert_eq!(texts(&*view), ["A", "open", "after", "b", "after"]);
}

#[test]
fn the_value_an_arm_takes_out() {
    let (vm, items) = tree(&["a"]);
    let view = Inside::new(vm);
    let child = item("child");
    items[0].set_child(Some(Rc::clone(&child)));
    assert_eq!(texts(&*view), ["a", "child", "after"]);

    // The same `Rc` keeps the arm, and is observed.
    let new = rebuilt(&*view, || {
        child.set_name("renamed".to_string());
        items[0].set_child(Some(Rc::clone(&child)));
    });
    assert!(new.is_empty(), "{new:?}");
    child.set_open(true);
    assert_eq!(texts(&*view), ["a", "renamed", "a.renamed", "after"]);

    // Another one builds it again, and lets go of the first.
    let other = item("other");
    let new = rebuilt(&*view, || items[0].set_child(Some(Rc::clone(&other))));
    assert_eq!(new, ["other"]);
    child.set_name("gone".to_string());
    assert_eq!(texts(&*view), ["a", "other", "after"]);
    assert_eq!(Rc::strong_count(&child), 1);
    items[0].set_child(None);
    assert_eq!(texts(&*view), ["a", "after"]);
    assert_eq!(Rc::strong_count(&other), 1);
}

// --- Single content, handlers, scopes, nested rows ----------------------------------------------

#[component(inherits VerticalLayout)]
struct Single {
    #[bindable]
    vm: Rc<Item>,
    body: view! {
        for item in vm.items {
            ContentControl {
                if item.open {
                    if item.count > 0 { Probe { label: "many" } } else { Probe { label: "none" } }
                } else {
                    Probe { label: item.name }
                }
            }
        }
    },
}

#[component]
impl Single {}

#[test]
fn a_branch_as_the_single_content_of_an_element() {
    let (vm, items) = tree(&["a", "b"]);
    let view = Single::new(vm);
    assert_eq!(texts(&*view), ["a", "b"]);
    logged();
    items[0].set_open(true);
    assert_eq!(texts(&*view), ["none", "b"]);
    assert_eq!(logged(), ["+none", "-a"]);
    items[0].set_count(2);
    assert_eq!(texts(&*view), ["many", "b"]);
    assert_eq!(logged(), ["+many", "-none"]);
}

#[elwindui::environment_key(name = row_size, value = i32, default = 1)]
struct RowSize;

#[component(inherits VerticalLayout)]
struct SizeProbe {
    #[prop(default = String::new())]
    tag: String,
    #[environment(row_size)]
    size: i32,
    body: view! { TextBlock { text: format!("{tag}={size}") } },
}

#[component]
impl SizeProbe {}

/// Every kind of thing a row may hold, in every position.
#[component(inherits VerticalLayout)]
struct Mixed {
    #[bindable]
    vm: Rc<Item>,
    #[prop(default = "-".to_string())]
    mark: String,
    #[prop(default = None)]
    picked: Option<String>,
    body: view! {
        for item in vm.items {
            EnvironmentScope {
                row_size: 7,
                TextBlock { text: format!("{}{mark}", item.name) }
                if item.open {
                    SizeProbe { tag: item.name }
                    for sub in item.items {
                        TextBlock { text: format!("{}/{}", item.name, sub.name) }
                        match sub.note {
                            Some(note) => {
                                TextBlock {
                                    text: note,
                                    on_tapped: |_| picked = Some(format!("{}:{}:{note}", item.name, sub.name)),
                                }
                            }
                            None => TextBlock { text: format!("{}?", sub.name) },
                        }
                    }
                }
            }
            for tag in item.tags { TextBlock { text: format!("{}#{tag}", item.name) } }
        }
    },
}

#[component]
impl Mixed {}

#[test]
fn rows_scopes_and_handlers_inside_an_arm() {
    let (vm, items) = tree(&["a", "b"]);
    items[1].set_tags(vec!["t".to_string()]);
    let view = Mixed::new(Rc::clone(&vm));
    assert_eq!(texts(&*view), ["a-", "b-", "b#t"]);
    let (_, subs) = tree(&["x", "y"]);
    items[0].set_items(subs.clone());
    items[0].set_open(true);
    assert_eq!(
        texts(&*view),
        ["a-", "a=7", "a/x", "x?", "a/y", "y?", "b-", "b#t"]
    );

    subs[1].set_note(Some("go".to_string()));
    let button = leaves(&*view)[5].clone();
    assert_eq!(text(&button), "go");
    tap(&button);
    assert_eq!(view.picked().as_deref(), Some("a:y:go"));
    items[0].set_name("A".to_string());
    view.set_mark("+".to_string());
    tap(&button);
    assert_eq!(view.picked().as_deref(), Some("A:y:go"));
    assert_eq!(
        texts(&*view),
        ["A+", "A=7", "A/x", "x?", "A/y", "go", "b+", "b#t"]
    );

    // Rows of the inner list move, come and go.
    let z = item("z");
    let new = rebuilt(&*view, || {
        items[0].set_items(vec![z.clone(), subs[0].clone()])
    });
    assert_eq!(new, ["A/z", "z?"]);
    assert_eq!(
        texts(&*view),
        ["A+", "A=7", "A/z", "z?", "A/x", "x?", "b+", "b#t"]
    );
    items[0].set_open(false);
    assert_eq!(texts(&*view), ["A+", "b+", "b#t"]);
    items[0].set_items(Vec::new());
    assert_eq!(Rc::strong_count(&z), 1);
    vm.set_items(Vec::new());
    assert!(texts(&*view).is_empty());
}

fn tap(element: &Rc<dyn UIElementExt>) {
    use elwindui::core::input::{KeyModifiers, RoutedEventArgs, TappedEventArgs};
    let args = TappedEventArgs {
        position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
        modifiers: KeyModifiers::default(),
    };
    elwindui::core::ui::dispatch_routed(element, "on_tapped", &args, &RoutedEventArgs::default());
}

// --- Templates ----------------------------------------------------------------------------------

#[component(inherits Control)]
struct Templated {
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = false)]
    all: bool,
    template: template_view!(|control: Self| {
        VerticalLayout {
            for item in control.items {
                TextBlock { text: item.name }
                if item.open || control.all { TextBlock { text: format!("{}!", item.name) } }
                VerticalLayout {
                    if let Some(note) = item.note { TextBlock { text: note } }
                }
            }
        }
    }),
}

#[component]
impl Templated {}

#[test]
fn rows_of_a_default_template() {
    let (_, items) = tree(&["a", "b"]);
    let control = Templated::new();
    control.set_items(items.clone());
    assert!(control.apply_template());
    check_template(&control, &items);
}

#[test]
fn rows_of_a_standalone_template_with_captured_values() {
    use elwindui::core::ui::ControlExt as _;
    let (_, items) = tree(&["a", "b"]);
    let suffix = "!".to_string();
    let template = elwindui::template_view!(|control: Templated| {
        VerticalLayout {
            for item in control.items {
                TextBlock { text: item.name }
                if item.open || control.all { TextBlock { text: format!("{}{suffix}", item.name) } }
                VerticalLayout {
                    if let Some(note) = item.note { TextBlock { text: note } }
                }
            }
        }
    });
    let control = Templated::__new_unmounted();
    control.set_items(items.clone());
    let root = template.__build(elwindui::core::ui::ControlTemplateContext {
        control: control.clone(),
        environment: elwindui::core::environment::EnvironmentContext::root(),
    });
    control.__prepare_template_presentation();
    control.__set_template_root(root);
    check_template(&control, &items);
}

fn check_template(control: &Rc<Templated>, items: &[Rc<Item>]) {
    assert_eq!(texts(&**control), ["a", "b"]);
    let new = rebuilt(&**control, || items[0].set_open(true));
    assert_eq!(new, ["a!"]);
    let new = rebuilt(&**control, || control.set_all(true));
    assert_eq!(new, ["b!"]);
    let new = rebuilt(&**control, || items[1].set_note(Some("n".to_string())));
    assert_eq!(new, ["n"]);
    assert_eq!(texts(&**control), ["a", "a!", "b", "b!", "n"]);
    control.set_all(false);
    items[0].set_name("A".to_string());
    assert_eq!(texts(&**control), ["A", "A!", "b", "n"]);
    control.set_items(vec![items[1].clone()]);
    assert_eq!(texts(&**control), ["b", "n"]);
    assert_eq!(Rc::strong_count(&items[0]), 1);
}

#[component(inherits VerticalLayout)]
struct ComparedItems {
    #[prop(default = 2)]
    limit: i32,
    #[prop(default = 1)]
    t: i32,
    #[prop(default = vec![1, 2, 3])]
    numbers: Vec<i32>,
    #[prop(default = vec![true, false])]
    flags: Vec<bool>,
    #[prop(default = vec!["a", "b"])]
    words: Vec<&'static str>,
    #[prop(default = vec!["a".to_string(), "b".to_string()])]
    texts: Vec<String>,
    #[prop(default = "b".to_string())]
    chosen: String,
    body: view! {
        // `name != value` is a comparison, whatever the name, and not the call of a macro.
        TextBlock { text: if t != limit { "N" } else { "E" } }
        for i in numbers {
            if i > limit { TextBlock { text: format!("{}", i) } }
            TextBlock { text: if i == limit { "=" } else { "-" } }
            for j in numbers {
                if i == j && !(j < limit) { TextBlock { text: "d" } }
            }
        }
        for flag in flags {
            if flag { TextBlock { text: "t" } }
            if !flag { TextBlock { text: "f" } }
            if flag && limit > 1 { TextBlock { text: "&" } }
        }
        for word in words {
            if word == "a" { TextBlock { text: word } }
        }
        for text in texts {
            if text == chosen { TextBlock { text: text } }
            if text != "a" { TextBlock { text: text } }
        }
    },
}

#[component]
impl ComparedItems {}

#[test]
fn an_item_is_compared_as_the_value_it_is() {
    let view = ComparedItems::new();
    let shown = || {
        let mut out = Vec::new();
        for child in view.visual_children() {
            let text = child.as_any().downcast_ref::<TextBlock>().expect("a text");
            out.push(text.text.borrow().clone());
        }
        out.concat()
    };
    assert_eq!(shown(), "N-=d3-dt&fabb");
    view.set_limit(1);
    assert_eq!(shown(), "E=d2-d3-dtfabb");
}

#[component(inherits VerticalLayout)]
struct Patterns {
    #[prop(default = Some(1))]
    given: Option<i32>,
    #[prop(default = vec![1, 2])]
    numbers: Vec<i32>,
    body: view! {
        TextBlock { text: if matches!(given, Some(1)) { "one" } else { "other" } }
        for i in numbers {
            if matches!(given, Some(n) if n == i) { TextBlock { text: format!("{i}") } }
        }
    },
}

#[component]
impl Patterns {}

#[test]
fn a_pattern_is_tested_in_an_attribute_and_in_a_row() {
    let view = Patterns::new();
    let shown = || {
        let text = |child: &Rc<dyn UIElementExt>| {
            let text = child.as_any().downcast_ref::<TextBlock>().expect("a text");
            text.text.borrow().clone()
        };
        view.visual_children().iter().map(text).collect::<Vec<_>>()
    };
    assert_eq!(shown(), ["one", "1"]);
    view.set_given(Some(2));
    assert_eq!(shown(), ["other", "2"]);
    view.set_given(None);
    assert_eq!(shown(), ["other"]);
}
