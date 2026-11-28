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

thread_local! {
    static PROBE_UPDATES: std::cell::RefCell<std::collections::HashMap<usize, u32>> =
        Default::default();
}

thread_local! {
    static PROBE_VALUES: std::cell::RefCell<std::collections::HashMap<usize, String>> =
        Default::default();
}

fn record_probe_value(slot: usize, value: String) {
    PROBE_VALUES.with(|values| values.borrow_mut().insert(slot, value));
}

fn record_probe_update(slot: usize, value: String) {
    PROBE_UPDATES.with(|updates| *updates.borrow_mut().entry(slot).or_default() += 1);
    record_probe_value(slot, value);
}

/// The last value a probe without an `#[id]` accessor (inside a `for`) reported for `slot`.
fn probe_value(slot: usize) -> String {
    PROBE_VALUES.with(|values| values.borrow().get(&slot).cloned().unwrap_or_default())
}

fn probe_updates(slot: usize) -> u32 {
    PROBE_UPDATES.with(|updates| updates.borrow().get(&slot).copied().unwrap_or_default())
}

/// Each probe reports its own `value` updates under its `slot` (every test runs on its own thread).
#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathProbe {
    #[param(default = 0usize)]
    slot: usize,
    #[prop]
    value: String,

    body: view! {
        on_mount {
            record_probe_value(slot, value.clone());
        }
        on_update(value): {
            record_probe_update(slot, value.clone());
        }
        TextBlock { text: value }
    },
}

#[elwindui::component]
impl OwnerPathProbe {}

/// Counts how often `probe.value` is re-set by its owning view from now on.
struct Updates {
    slot: usize,
    base: u32,
}

impl Updates {
    fn get(&self) -> u32 {
        probe_updates(self.slot) - self.base
    }
}

fn count_updates(probe: &Rc<OwnerPathProbe>) -> Updates {
    let slot = probe.slot();
    Updates {
        slot,
        base: probe_updates(slot),
    }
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
    assert_eq!(
        updates.get(),
        1,
        "an unrelated store property must not re-evaluate"
    );

    drop(view);
    store.set_count(3);
    assert_eq!(
        updates.get(),
        1,
        "a dropped view must not keep observing the store"
    );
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
    assert_eq!(
        probe.value(),
        "second",
        "the new instance is re-synchronized"
    );

    let before = updates.get();
    first.set_title("stale".to_string());
    assert_eq!(
        updates.get(),
        before,
        "the replaced instance no longer reaches the view"
    );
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
            slot: 1,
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
    assert_eq!(
        updates.get(),
        1,
        "an unrelated property must not re-evaluate"
    );

    let second = OwnerPathDocument::new();
    second.set_title("second".to_string());
    shell.set_document(Rc::clone(&second));
    assert_eq!(title.value(), "second");

    let before = updates.get();
    first.set_title("stale".to_string());
    assert_eq!(
        updates.get(),
        before,
        "the replaced intermediate owner no longer reaches the view"
    );

    second.set_title("second, edited".to_string());
    assert_eq!(title.value(), "second, edited");

    drop(view);
    drop(title);
    assert_eq!(
        Rc::strong_count(&first),
        1,
        "no subscription keeps the old owner alive"
    );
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
    assert_eq!(
        updates.get(),
        0,
        "the previous selection no longer reaches the view"
    );

    shell.set_selected(None);
    assert_eq!(selected.value(), "none");
    let before = updates.get();
    b.set_title("detached".to_string());
    assert_eq!(updates.get(), before);
    assert_eq!(
        Rc::strong_count(&b),
        1,
        "clearing the selection released its subscription"
    );

    drop(view);
}

// --- `if let` bindings ------------------------------------------------------------------------

thread_local! {
    static BOUND_EDITOR_MOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathBoundEditor {
    #[bindable]
    doc: Rc<OwnerPathDocument>,

    body: view! {
        on_mount {
            BOUND_EDITOR_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        TextBlock { text: doc.title }
    },
}

#[elwindui::component]
impl OwnerPathBoundEditor {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathBindingView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        #[id("bound")]
        let bound = OwnerPathProbe { value: doc.title };

        VerticalLayout {
            if let Some(doc) = shell.selected {
                VerticalLayout { bound }
            } else {
                OwnerPathProbe { value: "none" }
            }
            if let Some(editing) = shell.selected {
                OwnerPathBoundEditor { doc: editing }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathBindingView {}

#[test]
fn an_if_let_binding_follows_the_current_value_and_rebuilds_only_fixed_input_receivers() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathBindingView(shell: Rc::clone(&shell)));
    let bound = view.bound();
    let mounts = || BOUND_EDITOR_MOUNTS.with(Cell::get);
    assert_eq!(mounts(), 0, "the `else` arm is active while unbound");

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(bound.value(), "a");
    assert_eq!(mounts(), 1);

    a.set_title("a, edited".to_string());
    assert_eq!(bound.value(), "a, edited");
    assert_eq!(
        mounts(),
        1,
        "a property change of the bound owner does not rebuild"
    );

    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(mounts(), 1, "re-setting the same instance does not rebuild");

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(
        bound.value(),
        "b",
        "the arm stays and the binding is re-bound"
    );
    assert_eq!(
        mounts(),
        2,
        "only the element receiving the binding as a fixed input is rebuilt"
    );
    assert!(Rc::ptr_eq(&bound, &view.bound()));

    let updates = count_updates(&bound);
    a.set_title("stale".to_string());
    assert_eq!(
        updates.get(),
        0,
        "the previous binding no longer reaches the view"
    );

    shell.set_selected(None);
    let before = updates.get();
    b.set_title("detached".to_string());
    assert_eq!(updates.get(), before);

    drop(view);
    drop(bound);
    assert_eq!(Rc::strong_count(&a), 1);
    assert_eq!(Rc::strong_count(&b), 1);
}

// --- type paths: alias, crate path and an external crate --------------------------------------

type AliasedOwnerPathStore = OwnerPathStore;

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathTypePathView {
    body: view! {
        #[id("aliased")]
        let aliased = OwnerPathProbe { value: format!("{}", AliasedOwnerPathStore::instance().count) };
        #[id("crate_path")]
        let crate_path = OwnerPathProbe { value: format!("{}", crate::OwnerPathStore::instance().count) };
        #[id("external")]
        let external = OwnerPathProbe {
            value: format!("{}", elwindui_external_component_fixture::ExternalCounterStore::instance().count)
        };

        VerticalLayout { aliased crate_path external }
    },
}

#[elwindui::component]
impl OwnerPathTypePathView {}

#[test]
fn store_roots_follow_ordinary_rust_type_paths() {
    let view = OwnerPathTypePathView::new();
    OwnerPathStore::instance().set_count(40);
    assert_eq!(view.aliased().value(), "40");
    assert_eq!(view.crate_path().value(), "40");
    elwindui_external_component_fixture::ExternalCounterStore::instance().set_count(7);
    assert_eq!(view.external().value(), "7");
}

// --- `for` item nested owners ------------------------------------------------------------------

#[elwindui::viewmodel]
mod owner_path_row {
    pub struct OwnerPathRow {
        #[observable(default = OwnerPathDocument::new())]
        document: std::rc::Rc<OwnerPathDocument>,
    }
}

#[elwindui::viewmodel]
mod owner_path_rows {
    pub struct OwnerPathRows {
        #[observable(default = Vec::new())]
        rows: Vec<std::rc::Rc<OwnerPathRow>>,
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathForView {
    #[bindable]
    list: Rc<OwnerPathRows>,

    body: view! {
        VerticalLayout {
            for row in list.rows {
                OwnerPathProbe { slot: 50, value: row.document.title }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathForView {}

#[test]
fn a_for_item_nested_owner_follows_the_items_current_intermediate_owner() {
    let list = OwnerPathRows::new();
    let row = OwnerPathRow::new();
    let first = row.document();
    first.set_title("first".to_string());
    list.set_rows(vec![Rc::clone(&row)]);
    let view = elwindui::new!(OwnerPathForView(list: Rc::clone(&list)));
    assert_eq!(probe_value(50), "first");

    first.set_title("first, edited".to_string());
    assert_eq!(probe_value(50), "first, edited");

    let second = OwnerPathDocument::new();
    second.set_title("second".to_string());
    row.set_document(Rc::clone(&second));
    assert_eq!(probe_value(50), "second");

    let before = probe_updates(50);
    first.set_title("stale".to_string());
    assert_eq!(
        probe_updates(50),
        before,
        "the replaced owner no longer reaches the item"
    );

    second.set_title("second, edited".to_string());
    assert_eq!(probe_value(50), "second, edited");

    drop(view);
    assert_eq!(Rc::strong_count(&first), 1);
    assert_eq!(
        Rc::strong_count(&second),
        2,
        "only `row` still holds the current document"
    );
}

// --- opaque macros -------------------------------------------------------------------------------

macro_rules! owner_path_shout {
    ($value:expr) => {
        format!("{}!", $value)
    };
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathMacroView {
    body: view! {
        #[id("probe")]
        let probe = OwnerPathProbe { slot: 60, value: owner_path_shout!(OwnerPathStore::instance().count) };

        probe
    },
}

#[elwindui::component]
impl OwnerPathMacroView {}

#[test]
fn an_opaque_macro_argument_owner_path_is_read_and_followed() {
    let store = OwnerPathStore::instance();
    store.set_count(1);
    let view = OwnerPathMacroView::new();
    assert_eq!(view.probe().value(), "1!");
    store.set_count(2);
    assert_eq!(view.probe().value(), "2!");
    let before = probe_updates(60);
    store.set_unrelated(3);
    assert_eq!(
        probe_updates(60),
        before,
        "only the named property is a dependency"
    );
}

// --- ControlTemplate ------------------------------------------------------------------------------

thread_local! {
    static TEMPLATE_EDITOR_MOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathTemplateEditor {
    #[bindable]
    doc: Rc<OwnerPathDocument>,

    body: view! {
        on_mount {
            TEMPLATE_EDITOR_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        OwnerPathProbe { slot: 73, value: doc.title }
    },
}

#[elwindui::component]
impl OwnerPathTemplateEditor {}

#[elwindui::component(inherits ContentControl)]
struct OwnerPathTemplatedHost {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            OwnerPathProbe { slot: 70, value: format!("{}", OwnerPathStore::instance().unrelated) }
            OwnerPathProbe { slot: 71, value: shell.document.title }
            if let Some(doc) = shell.selected {
                OwnerPathProbe { slot: 72, value: doc.title }
            }
            if let Some(editing) = shell.selected {
                OwnerPathTemplateEditor { doc: editing }
            }
        }
    }),
}

#[elwindui::component]
impl OwnerPathTemplatedHost {}

#[test]
fn owner_paths_and_bindings_work_inside_a_control_template() {
    let shell = OwnerPathShell::new();
    shell.document().set_title("templated".to_string());
    let host = elwindui::new!(OwnerPathTemplatedHost(shell: Rc::clone(&shell)));
    assert!(elwindui::core::ui::UIElementExt::apply_template(&*host));
    let mounts = || TEMPLATE_EDITOR_MOUNTS.with(Cell::get);
    assert_eq!(probe_value(71), "templated");

    // Nested through a templated parent property.
    let next = OwnerPathDocument::new();
    next.set_title("next".to_string());
    let previous = shell.document();
    shell.set_document(Rc::clone(&next));
    assert_eq!(probe_value(71), "next");
    let before = probe_updates(71);
    previous.set_title("stale".to_string());
    assert_eq!(
        probe_updates(71),
        before,
        "the replaced owner no longer reaches the template"
    );
    next.set_title("next, edited".to_string());
    assert_eq!(probe_value(71), "next, edited");

    // Store.
    OwnerPathStore::instance().set_unrelated(9);
    assert_eq!(probe_value(70), "9");

    // Bindings and a fixed-input receiver.
    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(probe_value(72), "a");
    assert_eq!(probe_value(73), "a");
    assert_eq!(mounts(), 1);
    a.set_title("a, edited".to_string());
    assert_eq!(probe_value(72), "a, edited");
    assert_eq!(
        mounts(),
        1,
        "a property change of the binding does not rebuild"
    );

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(probe_value(72), "b");
    assert_eq!(probe_value(73), "b");
    assert_eq!(
        mounts(),
        2,
        "the fixed-input receiver is rebuilt for the new binding"
    );
    let before = probe_updates(72);
    a.set_title("stale".to_string());
    assert_eq!(probe_updates(72), before);

    drop(host);
}

// --- once! and arm sibling identity ---------------------------------------------------------------

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathOnceView {
    body: view! {
        #[id("probe")]
        let probe = OwnerPathProbe { slot: 80, value: once!(format!("{}", OwnerPathStore::instance().count)) };

        probe
    },
}

#[elwindui::component]
impl OwnerPathOnceView {}

#[test]
fn once_reads_an_owner_path_once_and_never_follows_it() {
    let store = OwnerPathStore::instance();
    store.set_count(5);
    let view = OwnerPathOnceView::new();
    assert_eq!(view.probe().value(), "5");
    let before = probe_updates(80);
    store.set_count(6);
    assert_eq!(view.probe().value(), "5");
    assert_eq!(probe_updates(80), before, "once! installs no subscription");
}

thread_local! {
    static SIBLING_MOUNTS: Cell<u32> = const { Cell::new(0) };
    static SIBLING_EDITOR_MOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathSibling {
    body: view! {
        on_mount {
            SIBLING_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        TextBlock { text: "sibling" }
    },
}

#[elwindui::component]
impl OwnerPathSibling {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathSiblingEditor {
    #[bindable]
    doc: Rc<OwnerPathDocument>,

    body: view! {
        on_mount {
            SIBLING_EDITOR_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        TextBlock { text: doc.title }
    },
}

#[elwindui::component]
impl OwnerPathSiblingEditor {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathSiblingView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        VerticalLayout {
            if let Some(doc) = shell.selected {
                OwnerPathSibling {}
                OwnerPathSiblingEditor { doc: doc }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathSiblingView {}

#[test]
fn rebinding_rebuilds_only_the_fixed_input_receiver_and_keeps_its_siblings() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathSiblingView(shell: Rc::clone(&shell)));
    let siblings = || SIBLING_MOUNTS.with(Cell::get);
    let editors = || SIBLING_EDITOR_MOUNTS.with(Cell::get);
    shell.set_selected(Some(OwnerPathDocument::new()));
    assert_eq!((siblings(), editors()), (1, 1));
    shell.set_selected(Some(OwnerPathDocument::new()));
    assert_eq!(
        (siblings(), editors()),
        (1, 2),
        "a different Rc rebuilds only the receiver; the sibling in the same arm is kept"
    );
    shell.set_selected(None);
    shell.set_selected(Some(OwnerPathDocument::new()));
    assert_eq!(
        (siblings(), editors()),
        (1, 3),
        "switching the arm away and back re-materializes only what was dropped"
    );
    drop(view);
}
