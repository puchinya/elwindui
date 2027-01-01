//! Issue #468: what a `#[computed]` field of a component may read, when it is computed, and how a
//! derived component replaces its expression.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths, dead_code)]

use std::cell::RefCell;
use std::rc::Rc;

use elwindui::component;
use elwindui::core::environment::application_environment;
use elwindui::core::ui::{UIElementExt, unmount_subtree};
use elwindui::ui::TextBlock;
use elwindui_external_component_fixture::{
    ExternalComputedBase, ExternalComputedBaseExt as _, ExternalComputedMiddle,
    ExternalComputedMiddleExt as _,
};

#[elwindui::viewmodel]
mod models {
    use super::*;

    pub struct Model {
        #[observable(default = 1)]
        count: i32,
        #[observable(default = "N".to_string())]
        name: String,
        #[observable(default = None)]
        next: Option<Rc<Model>>,
        #[computed(expr = count * 100)]
        hundreds: i32,
    }
}

#[elwindui::store]
mod limits {
    pub struct Limits {
        #[observable(default = 5)]
        max: i32,
    }
}

#[elwindui::environment_key(name = locale_tag, value = String, default = "en".to_string())]
struct LocaleTag;

#[elwindui::environment_key(name = model_in_scope, value = Rc<Model>, default = Model::new())]
struct ModelInScope;

thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

fn logged() -> Vec<String> {
    LOG.with(|log| std::mem::take(&mut *log.borrow_mut()))
}

/// Records each computation of the field that calls it.
fn seen<T: std::fmt::Display>(value: T) -> T {
    LOG.with(|log| log.borrow_mut().push(value.to_string()));
    value
}

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn shown(view: &impl UIElementExt) -> Vec<String> {
    view.visual_children().iter().flat_map(texts).collect()
}

#[component(inherits VerticalLayout)]
struct Owners {
    #[bindable]
    vm: Rc<Model>,
    // Each field is declared before what it reads.
    #[computed(expr = format!("{}/{}", doubled, if over { "over" } else { "under" }))]
    label: String,
    #[computed(expr = doubled > Limits::instance().max)]
    over: bool,
    #[computed(expr = vm.count * factor)]
    doubled: i32,
    #[prop(default = 2)]
    factor: i32,
    #[computed(expr = vm.next?.name.unwrap_or_default())]
    next_name: String,
    body: view! {
        TextBlock { text: label }
        if over {
            TextBlock { text: "!" }
        }
        TextBlock { text: format!("{}{next_name}", vm.name) }
    },
}

#[component]
impl Owners {}

#[test]
fn owner_paths_stores_and_later_fields_are_followed() {
    let vm = Model::new();
    let view = Owners::new(vm.clone());
    assert_eq!(shown(&*view), ["2/under", "N"]);

    vm.set_count(4);
    assert_eq!(view.doubled(), 8);
    assert_eq!(shown(&*view), ["8/over", "!", "N"]);
    Limits::instance().set_max(20);
    assert_eq!(shown(&*view), ["8/under", "N"]);
    view.set_factor(6);
    assert_eq!(shown(&*view), ["24/over", "!", "N"]);

    // The owner reached through another one is followed, and the one it replaced no longer is.
    let (first, second) = (Model::new(), Model::new());
    vm.set_next(Some(first.clone()));
    assert_eq!(shown(&*view)[2], "NN");
    first.set_name("first".into());
    assert_eq!(shown(&*view)[2], "Nfirst");
    second.set_name("second".into());
    vm.set_next(Some(second.clone()));
    assert_eq!(shown(&*view)[2], "Nsecond");
    first.set_name("stale".into());
    assert_eq!(view.next_name(), "second");
    second.set_name("new".into());
    assert_eq!(shown(&*view)[2], "Nnew");
    Limits::instance().set_max(5);
}

#[component(inherits VerticalLayout)]
struct Traced {
    #[bindable]
    vm: Rc<Model>,
    #[computed(expr = seen(vm.count))]
    count: i32,
    #[computed(expr = vm.next?.count.map(seen).unwrap_or_default())]
    next_count: i32,
    #[computed(expr = format!("{}+{}", count, vm.hundreds))]
    both: String,
    body: view! {
        TextBlock { text: both }
    },
}

#[component]
impl Traced {}

#[test]
fn a_replaced_or_unmounted_owner_is_not_followed() {
    let (vm, old, new) = (Model::new(), Model::new(), Model::new());
    vm.set_next(Some(old.clone()));
    let view = Traced::new(vm.clone());
    new.set_count(3);
    vm.set_next(Some(new.clone()));
    assert_eq!(view.next_count(), 3);
    logged();
    old.set_count(9);
    assert!(logged().is_empty());
    new.set_count(4);
    assert_eq!(view.next_count(), 4);
    vm.set_count(2);
    assert_eq!(shown(&*view), ["2+200"]);
    logged();

    let element: Rc<dyn UIElementExt> = view.clone();
    unmount_subtree(&element);
    new.set_count(5);
    vm.set_count(3);
    vm.set_next(None);
    assert!(logged().is_empty());
    let weak = Rc::downgrade(&view);
    drop((view, element));
    assert!(weak.upgrade().is_none());
    assert_eq!(Rc::strong_count(&vm), 1);
}

#[test]
fn a_change_is_notified_with_every_dependent_up_to_date() {
    let vm = Model::new();
    let view = Traced::new(vm.clone());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (weak, notified) = (Rc::downgrade(&view), seen.clone());
    let _subscription = view.subscribe_property_changed(move |_| {
        let view = weak.upgrade().unwrap();
        notified
            .borrow_mut()
            .push(format!("{} {}", view.count(), view.both()));
    });
    vm.set_count(2);
    let seen = seen.borrow();
    assert!(seen.len() >= 2, "{seen:?}");
    assert!(seen.iter().all(|state| state == "2 2+200"), "{seen:?}");
}

#[component(inherits VerticalLayout)]
struct FromEnvironment {
    #[computed(expr = shared.name.to_uppercase())]
    name: String,
    #[environment(model_in_scope)]
    shared: Rc<Model>,
    body: view! {
        TextBlock { text: name }
    },
}

#[component]
impl FromEnvironment {}

#[test]
fn an_owner_in_the_environment_is_followed() {
    let (first, second) = (Model::new(), Model::new());
    first.set_name("first".into());
    second.set_name("second".into());
    application_environment().set::<ModelInScope>(first.clone());
    let view = FromEnvironment::new();
    assert_eq!(shown(&*view), ["FIRST"]);
    first.set_name("a".into());
    assert_eq!(shown(&*view), ["A"]);
    application_environment().set::<ModelInScope>(second.clone());
    assert_eq!(shown(&*view), ["SECOND"]);
    first.set_name("stale".into());
    assert_eq!(shown(&*view), ["SECOND"]);
    second.set_name("b".into());
    assert_eq!(shown(&*view), ["B"]);
}

#[component(inherits VerticalLayout)]
struct Base {
    #[bindable]
    vm: Rc<Model>,
    #[prop(default = 1)]
    amount: i32,
    #[environment(locale_tag)]
    tag: String,
    #[computed(expr = amount + 1)]
    total: i32,
    #[computed(expr = format!("total {total}"))]
    caption: String,
    body: view! {
        TextBlock { text: caption }
        if total > 50 {
            TextBlock { text: "big" }
        }
    },
}

#[component]
impl Base {}

/// Reads what the base declares, in every kind of field.
#[component(inherits crate::Base)]
struct Reader {
    #[computed(expr = format!("{amount} {total} {tag} {}", vm.count))]
    summary: String,
    #[computed(expr = summary.len())]
    length: usize,
    body: view! {
        TextBlock { text: format!("{summary} {length}") }
    },
}

#[component]
impl Reader {}

#[test]
fn inherited_fields_are_followed() {
    application_environment().set::<LocaleTag>("ja".to_string());
    let vm = Model::new();
    let view = Reader::new(vm.clone());
    assert_eq!(shown(&*view), ["total 2", "1 2 ja 1 8"]);
    view.set_amount(10);
    assert_eq!(shown(&*view), ["total 11", "10 11 ja 1 10"]);
    vm.set_count(2);
    assert_eq!(shown(&*view)[1], "10 11 ja 2 10");
    application_environment().set::<LocaleTag>("fr".to_string());
    assert_eq!(shown(&*view)[1], "10 11 fr 2 10");
}

#[component(inherits crate::Base)]
struct Overriding {
    #[prop(default = 10)]
    factor: i32,
    #[overrides]
    #[computed(expr = amount * factor * vm.count)]
    total: i32,
    // An own field that follows the override.
    #[computed(expr = total + factor)]
    sum: i32,
    body: view! {
        TextBlock { text: format!("sum {sum}") }
    },
}

#[component]
impl Overriding {}

#[test]
fn an_override_replaces_the_expression_of_the_ancestor() {
    let vm = Model::new();
    let view = Overriding::new(vm.clone());
    assert_eq!(view.total(), 10);
    assert_eq!(shown(&*view), ["total 10", "sum 20"]);
    // What the ancestor's expression reads, what only the override reads, and an owner.
    view.set_amount(2);
    assert_eq!(shown(&*view), ["total 20", "sum 30"]);
    view.set_factor(30);
    assert_eq!(shown(&*view), ["total 60", "big", "sum 90"]);
    vm.set_count(0);
    assert_eq!(shown(&*view), ["total 0", "sum 30"]);
}

/// Two levels of overrides: the most-derived one counts.
#[component(inherits crate::Overriding)]
struct OverridingAgain {
    #[environment(locale_tag)]
    own_tag: String,
    #[overrides]
    #[computed(expr = own_tag.len() as i32 + amount)]
    total: i32,
    body: view! {
        TextBlock { text: own_tag }
    },
}

#[component]
impl OverridingAgain {}

#[test]
fn the_most_derived_override_counts() {
    application_environment().set::<LocaleTag>("ja".to_string());
    let view = OverridingAgain::new(Model::new());
    assert_eq!(shown(&*view), ["total 3", "sum 13", "ja"]);
    view.set_factor(20);
    assert_eq!(shown(&*view), ["total 3", "sum 23", "ja"]);
    view.set_amount(5);
    assert_eq!(shown(&*view), ["total 7", "sum 27", "ja"]);
    application_environment().set::<LocaleTag>("ja-JP".to_string());
    assert_eq!(shown(&*view), ["total 10", "sum 30", "ja-JP"]);
}

#[component(inherits elwindui_external_component_fixture::ExternalComputedMiddle)]
struct AcrossCrates {
    #[prop(default = 7)]
    extra: i32,
    #[overrides]
    #[computed(expr = amount + extra)]
    total: i32,
    #[computed(expr = total * 2)]
    twice: i32,
    body: view! {
        TextBlock { text: format!("twice {twice}") }
    },
}

#[component]
impl AcrossCrates {}

#[test]
fn an_override_reaches_an_ancestor_in_another_crate() {
    let base = ExternalComputedBase::new();
    assert_eq!(shown(&*base), ["total 2"]);
    let middle = ExternalComputedMiddle::new();
    assert_eq!(shown(&*middle), ["total 10", "x10"]);
    middle.set_factor(3);
    assert_eq!(shown(&*middle), ["total 3", "x3"]);

    let view = AcrossCrates::new();
    assert_eq!(shown(&*view), ["total 8", "x10", "twice 16"]);
    view.set_extra(1);
    assert_eq!(shown(&*view), ["total 2", "x10", "twice 4"]);
    view.set_amount(5);
    assert_eq!(shown(&*view), ["total 6", "x10", "twice 12"]);
}

#[component(inherits VerticalLayout)]
struct Expressions {
    #[prop(default = 3)]
    n: i32,
    #[prop(default = vec![1, 2, 3])]
    items: Vec<i32>,
    #[computed(expr = { let k = n + 1; if k > 3 { k } else { 0 } })]
    block: i32,
    #[computed(expr = match n { 0 => "zero".to_string(), k if k > 2 => format!("big{k}"), _ => String::new() })]
    arms: String,
    #[computed(expr = items.iter().filter(|n| **n > 1).count())]
    shadowed: usize,
    #[computed(expr = matches!(items.first(), Some(first) if *first == n))]
    first_is_n: bool,
    #[computed(expr = vec![format!("{n:>width$}", width = items.len())])]
    nested: Vec<String>,
    body: view! {
        TextBlock { text: format!("{block} {arms} {shadowed} {first_is_n} {}", nested[0]) }
    },
}

#[component]
impl Expressions {}

#[test]
fn locals_arms_closures_and_macros_read_the_fields_they_name() {
    let view = Expressions::new();
    let text = |view: &Expressions| {
        let (block, arms, shadowed) = (view.block(), view.arms(), view.shadowed());
        format!(
            "{block} {arms} {shadowed} {} {:?}",
            view.first_is_n(),
            view.nested()
        )
    };
    assert_eq!(text(&view), r#"4 big3 2 false ["  3"]"#);
    view.set_n(0);
    assert_eq!(text(&view), r#"0 zero 2 false ["  0"]"#);
    view.set_items(vec![0, 5]);
    assert_eq!(text(&view), r#"0 zero 1 true [" 0"]"#);
}

#[component(inherits VerticalLayout)]
struct LeadingBranches {
    #[prop(default = 2)]
    amount: i32,
    #[computed(expr = if amount > 1 { 1 } else { 2 } + amount)]
    after_if: i32,
    #[computed(expr = match amount { 0 => 1, _ => 3 } * 2)]
    after_match: i32,
    #[computed(expr = matches!(amount, 1 | 2) && amount > 1)]
    after_matches: bool,
    #[computed(expr = { amount } - 1)]
    after_block: i32,
    body: view! {
        TextBlock { text: format!("{after_if} {after_match} {after_matches} {after_block}") }
    },
}

#[component]
impl LeadingBranches {}

#[component(inherits crate::LeadingBranches)]
struct LeadingBranchOverride {
    #[overrides]
    #[computed(expr = if amount > 1 { 10 } else { 20 } + amount)]
    after_if: i32,
}

#[component]
impl LeadingBranchOverride {}

/// Rust ends a statement after `if {..}`, so the expression must stand as a value.
#[test]
fn computed_goes_on_after_a_leading_branch() {
    let view = LeadingBranches::new();
    assert_eq!(shown(&*view), ["3 6 true 1"]);
    view.set_amount(0);
    assert_eq!(shown(&*view), ["2 2 false -1"]);
    let view = LeadingBranchOverride::new();
    assert_eq!(shown(&*view), ["12 6 true 1"]);
}
