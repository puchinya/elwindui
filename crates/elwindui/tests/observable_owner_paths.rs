//! Issue #138: end-to-end proof of Observable owner paths (`docs/specs/dsl_spec.md` §3/§4/§9) —
//! store singleton references (`Type::instance().field`), Observable values injected through an
//! `#[environment]` field, and nested owner chains (`vm.document.title`, `vm.selected?.title`) —
//! through the real macro/codegen/runtime pipeline.
//!
//! `VerticalLayout`/`TextBlock` are virtual builtins, so these hosts run directly under the test
//! harness. Each displayed value is routed into a `Probe` child's `#[prop]`; counting the probe's
//! own property-change notifications shows exactly when the owning view re-evaluated it.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::Cell;
use std::rc::Rc;

use elwindui::core::reactive::ObservableExt;

#[elwindui::store]
mod owner_path_store {
    pub struct OwnerPathStore {
        #[observable(default = 0i32)]
        count: i32,

        #[observable(default = 0i32)]
        unrelated: i32,
    }
}

#[elwindui::viewmodel]
mod owner_path_document {
    pub struct OwnerPathDocument {
        #[observable(default = String::new())]
        title: String,
    }
}

#[elwindui::viewmodel]
mod owner_path_shell {
    pub struct OwnerPathShell {
        #[observable(default = OwnerPathDocument::new())]
        document: std::rc::Rc<OwnerPathDocument>,

        #[observable(default = None)]
        selected: Option<std::rc::Rc<OwnerPathDocument>>,

        #[observable(default = 0i32)]
        unrelated: i32,
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathProbe {
    #[prop]
    value: String,

    body: view! {
        TextBlock { text: value }
    },
}

#[elwindui::component]
impl OwnerPathProbe {}

/// Counts how often `probe.value` is re-set by its owning view.
fn count_updates(probe: &Rc<OwnerPathProbe>) -> Rc<Cell<u32>> {
    let updates = Rc::new(Cell::new(0));
    let counter = updates.clone();
    std::mem::forget(ObservableExt::subscribe_property_changed(&**probe, move |property| {
        if property == "value" {
            counter.set(counter.get() + 1);
        }
    }));
    updates
}

// --- store singleton ------------------------------------------------------------------------

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathStoreView {
    body: view! {
        #[id("probe")]
        let probe = OwnerPathProbe { value: format!("count={}", OwnerPathStore::instance().count) };

        probe
    },
}

#[elwindui::component]
impl OwnerPathStoreView {}

#[test]
fn a_store_reference_displays_and_follows_only_its_own_property() {
    let store = OwnerPathStore::instance();
    store.set_count(1);
    let view = OwnerPathStoreView::new();
    let probe = view.probe();
    assert_eq!(probe.value(), "count=1");
    let updates = count_updates(&probe);

    store.set_count(2);
    assert_eq!(probe.value(), "count=2");
    assert_eq!(updates.get(), 1);

    store.set_unrelated(5);
    assert_eq!(updates.get(), 1, "an unrelated store property must not re-evaluate");

    drop(view);
    store.set_count(3);
    assert_eq!(updates.get(), 1, "a dropped view must not keep observing the store");
}

// --- environment-injected Observable --------------------------------------------------------

#[elwindui::environment_key(
    name = owner_path_document_key,
    value = std::rc::Rc<OwnerPathDocument>,
    default = OwnerPathDocument::new()
)]
pub struct OwnerPathDocumentKey;

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathEnvironmentView {
    #[environment(owner_path_document_key)]
    document: Rc<OwnerPathDocument>,

    body: view! {
        #[id("probe")]
        let probe = OwnerPathProbe { value: document.title };

        probe
    },
}

#[elwindui::component]
impl OwnerPathEnvironmentView {}

#[test]
fn an_environment_observable_follows_both_property_and_instance_changes() {
    let environment = elwindui::core::environment::application_environment();
    let first = OwnerPathDocument::new();
    first.set_title("first".to_string());
    environment.set::<OwnerPathDocumentKey>(Rc::clone(&first));

    let view = OwnerPathEnvironmentView::new();
    let probe = view.probe();
    assert_eq!(probe.value(), "first");
    let updates = count_updates(&probe);

    first.set_title("first, edited".to_string());
    assert_eq!(probe.value(), "first, edited");
    assert_eq!(updates.get(), 1);

    let second = OwnerPathDocument::new();
    second.set_title("second".to_string());
    environment.set::<OwnerPathDocumentKey>(Rc::clone(&second));
    assert_eq!(probe.value(), "second", "the new instance is re-synchronized");

    let before = updates.get();
    first.set_title("stale".to_string());
    assert_eq!(updates.get(), before, "the replaced instance no longer reaches the view");
    assert_eq!(probe.value(), "second");

    second.set_title("second, edited".to_string());
    assert_eq!(probe.value(), "second, edited");

    let before = updates.get();
    environment.set::<OwnerPathDocumentKey>(Rc::clone(&second));
    second.set_title("same instance".to_string());
    assert_eq!(
        updates.get(),
        before + 1,
        "re-setting the same instance neither resubscribes nor duplicates notifications"
    );

    drop(view);
    assert_eq!(Rc::strong_count(&first), 1);
}

// --- nested and optional-chained owners -----------------------------------------------------

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathNestedView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        #[id("title")]
        let title = OwnerPathProbe { value: shell.document.title };
        #[id("selected")]
        let selected = OwnerPathProbe {
            value: shell.selected?.title.unwrap_or_else(|| "none".to_string())
        };

        title
        selected
    },
}

#[elwindui::component]
impl OwnerPathNestedView {}

#[test]
fn a_nested_owner_moves_its_subscription_when_the_intermediate_owner_changes() {
    let shell = OwnerPathShell::new();
    let first = shell.document();
    first.set_title("first".to_string());
    let view = elwindui::new!(OwnerPathNestedView(shell: Rc::clone(&shell)));
    let title = view.title();
    assert_eq!(title.value(), "first");
    let updates = count_updates(&title);

    first.set_title("first, edited".to_string());
    assert_eq!(title.value(), "first, edited");
    assert_eq!(updates.get(), 1);

    shell.set_unrelated(1);
    assert_eq!(updates.get(), 1, "an unrelated property must not re-evaluate");

    let second = OwnerPathDocument::new();
    second.set_title("second".to_string());
    shell.set_document(Rc::clone(&second));
    assert_eq!(title.value(), "second");

    let before = updates.get();
    first.set_title("stale".to_string());
    assert_eq!(updates.get(), before, "the replaced intermediate owner no longer reaches the view");

    second.set_title("second, edited".to_string());
    assert_eq!(title.value(), "second, edited");

    drop(view);
    drop(title);
    assert_eq!(Rc::strong_count(&first), 1, "no subscription keeps the old owner alive");
}

#[test]
fn an_optional_chain_subscribes_only_while_the_owner_is_present() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathNestedView(shell: Rc::clone(&shell)));
    let selected = view.selected();
    assert_eq!(selected.value(), "none");

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(selected.value(), "a");

    a.set_title("a, edited".to_string());
    assert_eq!(selected.value(), "a, edited");

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(selected.value(), "b");
    let updates = count_updates(&selected);
    a.set_title("stale".to_string());
    assert_eq!(updates.get(), 0, "the previous selection no longer reaches the view");

    shell.set_selected(None);
    assert_eq!(selected.value(), "none");
    let before = updates.get();
    b.set_title("detached".to_string());
    assert_eq!(updates.get(), before);
    assert_eq!(Rc::strong_count(&b), 1, "clearing the selection released its subscription");

    drop(view);
}
