//! Issue #462: the values a derived view root passes to its generated base arrive before the base
//! builds its own view, whether they are constants, defaults, or given at the use site.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::ui::{LayoutExt as _, UIElementExt};
use elwindui::ui::TextBlock;
use elwindui_external_component_fixture::ExternalDefaultsBaseExt as _;
use std::cell::Cell;
use std::rc::Rc;

/// The text the base's own view shows: its first child's.
fn base_text(view: &impl elwindui::core::ui::LayoutExt) -> String {
    let child: Rc<dyn UIElementExt> = view.children().to_vec()[0].clone();
    child
        .as_any()
        .downcast_ref::<TextBlock>()
        .expect("the base places a TextBlock first")
        .text
        .borrow()
        .to_string()
}

#[elwindui::environment_key(name = initial_label, value = String, default = "no label".to_string())]
pub struct LabelKey;

thread_local! {
    static NOTE_UPDATES: Cell<usize> = const { Cell::new(0) };
}

#[component(inherits VerticalLayout)]
struct Base {
    #[param]
    title: String,
    #[param(default = 1)]
    step: i32,
    #[param(default = None)]
    hint: Option<String>,
    #[prop(default = String::from("base"))]
    note: String,
    #[computed(expr = format!("<{note}>"))]
    decorated: String,
    body: view! {
        on_update(note): {
            NOTE_UPDATES.with(|count| count.set(count.get() + 1));
        }
        TextBlock { text: format!("{title}/{step}/{hint:?}/{note}/{decorated}") }
    },
}

#[component]
impl Base {}

#[component(inherits crate::Base)]
struct Derived {
    #[param(default = 3)]
    number: i32,
    #[param(default = String::from("dh"))]
    tip: String,
    #[prop(default = String::from("dn"))]
    memo: String,
    body: view! {
        title: "T"
        step: number
        hint: tip
        note: memo
        TextBlock { text: "own" }
    },
}

#[component]
impl Derived {}

#[component(inherits crate::Base)]
struct OnceDerived {
    #[prop(default = 3)]
    number: i32,
    #[prop(default = String::from("dn"))]
    memo: String,
    body: view! {
        title: "T"
        step: once!(number)
        note: once!(format!("{memo}!"))
        TextBlock { text: "own" }
    },
}

#[component]
impl OnceDerived {}

/// Two generated levels above the author of the values.
#[component(inherits crate::Derived)]
struct GrandChild {
    #[prop(default = String::from("gc"))]
    label: String,
    #[param(default = 8)]
    amount: i32,
    body: view! {
        memo: label
        number: amount
        TextBlock { text: "grandchild" }
    },
}

#[component]
impl GrandChild {}

#[component(inherits crate::Base)]
struct FromEnvironment {
    #[environment(initial_label)]
    label: String,
    #[computed(expr = format!("[{label}]"))]
    shown: String,
    body: view! {
        title: "T"
        note: shown
        TextBlock { text: "own" }
    },
}

#[component]
impl FromEnvironment {}

#[component(inherits elwindui_external_component_fixture::ExternalDefaultsBase)]
struct External {
    #[param(default = 3)]
    number: i32,
    #[prop(default = String::from("dn"))]
    memo: String,
    #[prop(default = true)]
    on: bool,
    body: view! {
        title: "T"
        step: number
        note: once!(memo)
        flag: on
        TextBlock { text: "own" }
    },
}

#[component]
impl External {}

/// Declares nothing of the external base's inputs itself.
#[component(inherits elwindui_external_component_fixture::ExternalDefaultsBase)]
struct LocalOfExternal {
    body: view! { TextBlock { text: "local" } },
}

#[component]
impl LocalOfExternal {}

#[component(inherits VerticalLayout)]
struct UsesLocal {
    #[prop(default = 6)]
    changing: i32,
    #[param(default = 7)]
    settled: i32,
    #[prop(default = vec![1, 2])]
    items: Vec<i32>,
    #[prop(default = true)]
    on: bool,
    body: view! {
        LocalOfExternal { title: "constant", step: 4 }
        LocalOfExternal { title: "settled", step: settled }
        LocalOfExternal { title: "once", step: once!(changing) }
        if on {
            LocalOfExternal { title: "branch", step: 5 }
        } else {
            LocalOfExternal { title: "other", step: 6 }
        }
        for item in items {
            LocalOfExternal { title: "row", step: item }
        }
    },
}

#[component]
impl UsesLocal {}

#[test]
fn a_use_site_sets_a_defaulted_param_of_another_crates_ancestor() {
    let view = elwindui::new!(UsesLocal(changing: 9, settled: 8));
    let texts: Vec<String> = view
        .children()
        .to_vec()
        .iter()
        .map(|child| {
            base_text(
                child
                    .as_any()
                    .downcast_ref::<LocalOfExternal>()
                    .expect("every child is a LocalOfExternal"),
            )
        })
        .collect();
    assert_eq!(
        texts,
        [
            "constant:false:4",
            "settled:false:8",
            "once:false:9",
            "branch:false:5",
            "row:false:1",
            "row:false:2",
        ]
    );
}

#[test]
fn the_base_builds_its_view_from_the_values_it_is_given() {
    let view = Derived::new();
    assert_eq!(base_text(&*view), "T/3/Some(\"dh\")/dn/<dn>");
    let view = elwindui::new!(Derived(number: 5, tip: "given", memo: "m"));
    assert_eq!(base_text(&*view), "T/5/Some(\"given\")/m/<m>");
    assert_eq!(view.base.step(), 5);
    view.set_memo("later".to_string());
    assert_eq!(base_text(&*view), "T/5/Some(\"given\")/later/<later>");
}

#[test]
fn once_passes_the_first_value_only() {
    let view = elwindui::new!(OnceDerived(number: 6, memo: "first"));
    assert_eq!(base_text(&*view), "T/6/None/first!/<first!>");
    view.set_memo("later".to_string());
    view.set_number(7);
    assert_eq!(base_text(&*view), "T/6/None/first!/<first!>");
}

#[test]
fn values_pass_through_several_levels() {
    let view = elwindui::new!(GrandChild(label: "deep", amount: 9));
    assert_eq!(base_text(&*view), "T/9/Some(\"dh\")/deep/<deep>");
    view.set_label("deeper".to_string());
    assert_eq!(base_text(&*view), "T/9/Some(\"dh\")/deeper/<deeper>");
}

#[test]
fn an_environment_value_is_resolved_first() {
    let environment = EnvironmentContext::root();
    environment.set::<LabelKey>("env".to_string());
    let view = FromEnvironment::__new_unmounted();
    FromEnvironmentExt::mount(&*view, environment.clone());
    assert_eq!(base_text(&*view), "T/1/None/[env]/<[env]>");
    environment.set::<LabelKey>("changed".to_string());
    assert_eq!(base_text(&*view), "T/1/None/[changed]/<[changed]>");
}

#[test]
fn another_crates_base_gets_them_the_same_way() {
    let view = elwindui::new!(External(number: 4, memo: "m", on: false));
    assert_eq!(base_text(&*view), "T:false:4m");
    assert_eq!(view.base.note(), "m");
    view.set_memo("later".to_string());
    assert_eq!(view.base.note(), "m");
}

#[test]
fn a_value_given_before_the_mount_is_not_an_update() {
    NOTE_UPDATES.with(|count| count.set(0));
    let view = elwindui::new!(OnceDerived(memo: "first"));
    let _ = &view;
    assert_eq!(NOTE_UPDATES.with(Cell::get), 0);
}
