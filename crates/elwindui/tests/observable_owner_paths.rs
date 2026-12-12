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

        #[observable(default = 0.0f32)]
        volume: f32,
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

        #[observable(default = false)]
        extra: bool,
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
    // Issue #360 (`docs/specs/dsl_spec.md` §5): a branch that is left is discarded, so selecting
    // it again builds the sibling afresh too. This used to read (1, 3) only because a branch whose
    // receiver became a nested region fell back to eager construction and kept the sibling.
    assert_eq!(
        (siblings(), editors()),
        (2, 3),
        "switching the arm away and back builds the whole arm afresh"
    );
    drop(view);
}

// --- nested fixed-input receivers ------------------------------------------------------------------

thread_local! {
    static NESTED_TOOLBAR_MOUNTS: Cell<u32> = const { Cell::new(0) };
    static NESTED_EDITOR_MOUNTS: Cell<u32> = const { Cell::new(0) };
    static NESTED_EDITOR_UNMOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathToolBar {
    body: view! {
        on_mount {
            NESTED_TOOLBAR_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        TextBlock { text: "toolbar" }
    },
}

#[elwindui::component]
impl OwnerPathToolBar {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathDocumentEditor {
    #[bindable]
    document: Rc<OwnerPathDocument>,

    body: view! {
        on_mount {
            NESTED_EDITOR_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        on_unmount {
            NESTED_EDITOR_UNMOUNTS.with(|unmounts| unmounts.set(unmounts.get() + 1));
        }
        OwnerPathProbe { slot: 90, value: document.title }
    },
}

#[elwindui::component]
impl OwnerPathDocumentEditor {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathNestedReceiverView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        VerticalLayout {
            if let Some(doc) = shell.selected {
                VerticalLayout {
                    OwnerPathToolBar {}
                    OwnerPathDocumentEditor { document: doc }
                }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathNestedReceiverView {}

#[test]
fn a_nested_fixed_input_receiver_is_rebuilt_while_its_layout_and_siblings_stay() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathNestedReceiverView(shell: Rc::clone(&shell)));
    let toolbars = || NESTED_TOOLBAR_MOUNTS.with(Cell::get);
    let editors = || NESTED_EDITOR_MOUNTS.with(Cell::get);
    let unmounted = || NESTED_EDITOR_UNMOUNTS.with(Cell::get);

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!((toolbars(), editors(), unmounted()), (1, 1, 0));
    assert_eq!(probe_value(90), "a");

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(
        (toolbars(), editors(), unmounted()),
        (1, 2, 1),
        "only the nested receiver is rebuilt; the old one is unmounted, the toolbar kept"
    );
    assert_eq!(
        probe_value(90),
        "b",
        "the new receiver is initialized from the new binding"
    );

    let before = probe_updates(90);
    a.set_title("stale".to_string());
    assert_eq!(
        probe_updates(90),
        before,
        "the old receiver no longer observes the old owner"
    );
    b.set_title("b, edited".to_string());
    assert_eq!(probe_value(90), "b, edited");

    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(editors(), 2, "the same Rc does not rebuild");
    drop(view);
}

// --- TwoWay at runtime -----------------------------------------------------------------------------
//
// A Core `Slider` driven through accessibility (`SetValue`) runs the very widget→model callback
// codegen installed for `<=>`, without a native host; `Button` `Activate` dispatches `on_click`.

#[elwindui::viewmodel]
mod owner_path_level {
    pub struct OwnerPathLevel {
        #[observable(default = 0.0f32)]
        level: f32,
    }
}

#[elwindui::viewmodel]
mod owner_path_levels {
    pub struct OwnerPathLevels {
        #[observable(default = OwnerPathLevel::new())]
        current: std::rc::Rc<OwnerPathLevel>,

        #[observable(default = None)]
        selected: Option<std::rc::Rc<OwnerPathLevel>>,
    }
}

#[elwindui::environment_key(
    name = owner_path_level_key,
    value = std::rc::Rc<OwnerPathLevel>,
    default = OwnerPathLevel::new()
)]
pub struct OwnerPathLevelKey;

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathTwoWayView {
    #[bindable]
    levels: Rc<OwnerPathLevels>,
    #[environment(owner_path_level_key)]
    injected: Rc<OwnerPathLevel>,

    body: view! {
        #[id("store_slider")]
        let store_slider = Slider { min: 0.0, max: 100.0, value <=> OwnerPathStore::instance().volume };
        #[id("env_slider")]
        let env_slider = Slider { min: 0.0, max: 100.0, value <=> injected.level };
        #[id("nested_slider")]
        let nested_slider = Slider { min: 0.0, max: 100.0, value <=> levels.current.level };
        #[id("bound_slider")]
        let bound_slider = Slider { min: 0.0, max: 100.0, value <=> chosen.level };
        #[id("bump")]
        let bump = Button { text: "bump", on_click: || chosen.set_level(99.0) };
        #[id("store_probe")]
        let store_probe = OwnerPathProbe { slot: 101, value: format!("{}", OwnerPathStore::instance().volume) };

        VerticalLayout {
            store_slider
            env_slider
            nested_slider
            store_probe
            if let Some(chosen) = levels.selected {
                VerticalLayout { bound_slider bump }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathTwoWayView {}

fn user_sets(slider: &Rc<elwindui::ui::Slider>, value: f32) {
    use elwindui::core::accessibility::AccessibilityAction;
    assert!(
        elwindui::core::ui::UIElementExt::perform_accessibility_action(
            &**slider,
            AccessibilityAction::SetValue(value as f64)
        )
    );
}

/// The slider's displayed value, read through its public accessibility semantics.
fn shown(slider: &Rc<elwindui::ui::Slider>) -> f32 {
    elwindui::core::ui::UIElementExt::intrinsic_accessibility_semantics(&**slider)
        .and_then(|semantics| semantics.state.value_range)
        .expect("a slider publishes its value range")
        .value as f32
}

#[test]
fn two_way_writes_reach_only_the_current_owner_on_every_root() {
    let environment = elwindui::core::environment::application_environment();
    let env_a = OwnerPathLevel::new();
    environment.set::<OwnerPathLevelKey>(Rc::clone(&env_a));
    let levels = OwnerPathLevels::new();
    let nested_a = levels.current();
    let view = elwindui::new!(OwnerPathTwoWayView(levels: Rc::clone(&levels)));

    // Store: a user write reaches the store, and the model→widget echo re-evaluates the probe once.
    let store = OwnerPathStore::instance();
    let before = probe_updates(101);
    user_sets(&view.store_slider(), 10.0);
    assert_eq!(store.volume(), 10.0);
    assert_eq!(
        probe_updates(101),
        before + 1,
        "one setter notification, no extra resync"
    );
    store.set_volume(20.0);
    assert_eq!(shown(&view.store_slider()), 20.0);

    // Environment: writes reach A, then B after the effective value is replaced; A goes stale.
    user_sets(&view.env_slider(), 11.0);
    assert_eq!(env_a.level(), 11.0);
    let env_b = OwnerPathLevel::new();
    env_b.set_level(40.0);
    environment.set::<OwnerPathLevelKey>(Rc::clone(&env_b));
    assert_eq!(
        shown(&view.env_slider()),
        40.0,
        "the replacement is displayed"
    );
    user_sets(&view.env_slider(), 12.0);
    assert_eq!(
        (env_a.level(), env_b.level()),
        (11.0, 12.0),
        "only B is written"
    );
    env_a.set_level(77.0);
    assert_eq!(
        shown(&view.env_slider()),
        12.0,
        "stale A does not reach the widget"
    );

    // Nested owner.
    user_sets(&view.nested_slider(), 13.0);
    assert_eq!(nested_a.level(), 13.0);
    let nested_b = OwnerPathLevel::new();
    nested_b.set_level(50.0);
    levels.set_current(Rc::clone(&nested_b));
    assert_eq!(shown(&view.nested_slider()), 50.0);
    user_sets(&view.nested_slider(), 14.0);
    assert_eq!((nested_a.level(), nested_b.level()), (13.0, 14.0));
    nested_a.set_level(88.0);
    assert_eq!(shown(&view.nested_slider()), 14.0);

    // Arm binding, including a closure dispatched after rebinding.
    let bound_a = OwnerPathLevel::new();
    levels.set_selected(Some(Rc::clone(&bound_a)));
    user_sets(&view.bound_slider(), 15.0);
    assert_eq!(bound_a.level(), 15.0);
    let bound_b = OwnerPathLevel::new();
    bound_b.set_level(60.0);
    levels.set_selected(Some(Rc::clone(&bound_b)));
    assert_eq!(shown(&view.bound_slider()), 60.0);
    user_sets(&view.bound_slider(), 16.0);
    assert_eq!((bound_a.level(), bound_b.level()), (15.0, 16.0));
    bound_a.set_level(66.0);
    assert_eq!(shown(&view.bound_slider()), 16.0);
    use elwindui::core::accessibility::AccessibilityAction;
    assert!(
        elwindui::core::ui::UIElementExt::perform_accessibility_action(
            &*view.bump(),
            AccessibilityAction::Activate
        )
    );
    assert_eq!(
        (bound_a.level(), bound_b.level()),
        (66.0, 99.0),
        "the click closure acts on the current binding"
    );

    drop(view);
}

// --- ControlTemplate optional parent property ---------------------------------------------------

#[elwindui::component(inherits ContentControl)]
struct OwnerPathOptionalTemplatedHost {
    #[prop]
    selected: Option<Rc<OwnerPathDocument>>,

    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            OwnerPathProbe {
                slot: 110,
                value: templated_parent.selected?.title.unwrap_or_else(|| "none".to_string())
            }
            OwnerPathProbe {
                slot: 111,
                value: selected?.title.unwrap_or_else(|| "none".to_string())
            }
        }
    }),
}

#[elwindui::component]
impl OwnerPathOptionalTemplatedHost {}

#[test]
fn an_optional_templated_parent_property_is_an_owner_path() {
    let host = OwnerPathOptionalTemplatedHost::new();
    assert!(elwindui::core::ui::UIElementExt::apply_template(&*host));
    let both = || (probe_value(110), probe_value(111));
    assert_eq!(both(), ("none".to_string(), "none".to_string()));

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    host.set_selected(Some(Rc::clone(&a)));
    assert_eq!(both(), ("a".to_string(), "a".to_string()));
    a.set_title("a, edited".to_string());
    assert_eq!(both(), ("a, edited".to_string(), "a, edited".to_string()));

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    host.set_selected(Some(Rc::clone(&b)));
    assert_eq!(both(), ("b".to_string(), "b".to_string()));
    let before = (probe_updates(110), probe_updates(111));
    a.set_title("stale".to_string());
    assert_eq!(
        (probe_updates(110), probe_updates(111)),
        before,
        "stale A is ignored"
    );

    host.set_selected(None);
    assert_eq!(both(), ("none".to_string(), "none".to_string()));
    let before = (probe_updates(110), probe_updates(111));
    b.set_title("detached".to_string());
    assert_eq!(
        (probe_updates(110), probe_updates(111)),
        before,
        "B is released on None"
    );
    assert_eq!(Rc::strong_count(&b), 1);

    host.set_selected(Some(Rc::clone(&a)));
    assert_eq!(probe_value(110), "stale");
    // A template's observers are owned by the template instance and released by its unmount hook.
    host.unmount();
    host.set_selected(None);
    assert_eq!(
        Rc::strong_count(&a),
        1,
        "unmounting the template releases every observer"
    );
}

// --- nested receiver inside a ControlTemplate ------------------------------------------------------

#[elwindui::component(inherits ContentControl)]
struct OwnerPathTemplatedNestedReceiverHost {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            if let Some(doc) = shell.selected {
                VerticalLayout {
                    OwnerPathToolBar {}
                    OwnerPathDocumentEditor { document: doc }
                }
            }
        }
    }),
}

#[elwindui::component]
impl OwnerPathTemplatedNestedReceiverHost {}

#[test]
fn a_nested_fixed_input_receiver_is_rebuilt_inside_a_control_template() {
    let shell = OwnerPathShell::new();
    let host = elwindui::new!(OwnerPathTemplatedNestedReceiverHost(shell: Rc::clone(&shell)));
    assert!(elwindui::core::ui::UIElementExt::apply_template(&*host));
    let toolbars = || NESTED_TOOLBAR_MOUNTS.with(Cell::get);
    let editors = || NESTED_EDITOR_MOUNTS.with(Cell::get);
    let unmounted = || NESTED_EDITOR_UNMOUNTS.with(Cell::get);

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!((toolbars(), editors(), unmounted()), (1, 1, 0));
    assert_eq!(probe_value(90), "a");

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!((toolbars(), editors(), unmounted()), (1, 2, 1));
    assert_eq!(probe_value(90), "b");
    let before = probe_updates(90);
    a.set_title("stale".to_string());
    assert_eq!(probe_updates(90), before);
    host.unmount();
}

// --- EnvironmentScope override --------------------------------------------------------------------

thread_local! {
    static SCOPED_SLIDERS: std::cell::RefCell<std::collections::HashMap<usize, Rc<elwindui::ui::Slider>>> =
        Default::default();
}

fn scoped_slider(slot: usize) -> Rc<elwindui::ui::Slider> {
    SCOPED_SLIDERS.with(|sliders| sliders.borrow()[&slot].clone())
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathScopedReader {
    #[param(default = 0usize)]
    slot: usize,
    #[environment(owner_path_level_key)]
    injected: Rc<OwnerPathLevel>,

    body: view! {
        on_mount {
            let slider = self.slider();
            SCOPED_SLIDERS.with(|sliders| sliders.borrow_mut().insert(slot, slider));
        }
        #[id("slider")]
        let slider = Slider { min: 0.0, max: 100.0, value <=> injected.level };

        VerticalLayout {
            slider
            OwnerPathProbe { slot: slot, value: format!("{}", injected.level) }
        }
    },
}

#[elwindui::component]
impl OwnerPathScopedReader {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathScopeHost {
    #[prop(default = OwnerPathLevel::new())]
    local: Rc<OwnerPathLevel>,

    body: view! {
        VerticalLayout {
            EnvironmentScope {
                owner_path_level_key: local

                OwnerPathScopedReader { slot: 120 }
            }
            OwnerPathScopedReader { slot: 121 }
        }
    },
}

#[elwindui::component]
impl OwnerPathScopeHost {}

#[test]
fn an_environment_scope_override_is_followed_separately_from_the_inherited_value() {
    let environment = elwindui::core::environment::application_environment();
    let inherited = OwnerPathLevel::new();
    inherited.set_level(1.0);
    environment.set::<OwnerPathLevelKey>(Rc::clone(&inherited));
    let host = OwnerPathScopeHost::new();
    let local_a = host.local();
    local_a.set_level(2.0);
    assert_eq!(
        (probe_value(120), probe_value(121)),
        ("2".to_string(), "1".to_string())
    );

    // A change of the inherited value reaches only the subtree that does not override it.
    let inherited_b = OwnerPathLevel::new();
    inherited_b.set_level(3.0);
    environment.set::<OwnerPathLevelKey>(Rc::clone(&inherited_b));
    assert_eq!(
        (probe_value(120), probe_value(121)),
        ("2".to_string(), "3".to_string())
    );

    // Replacing the local override rebinds the overridden subtree; the old local owner goes stale.
    let local_b = OwnerPathLevel::new();
    local_b.set_level(4.0);
    host.set_local(Rc::clone(&local_b));
    assert_eq!(probe_value(120), "4");
    let before = probe_updates(120);
    local_a.set_level(9.0);
    assert_eq!(
        probe_updates(120),
        before,
        "the old override no longer reaches the subtree"
    );

    // TwoWay writes go to each subtree's current owner.
    user_sets(&scoped_slider(120), 5.0);
    user_sets(&scoped_slider(121), 6.0);
    assert_eq!(
        (local_b.level(), inherited_b.level(), local_a.level()),
        (5.0, 6.0, 9.0)
    );

    SCOPED_SLIDERS.with(|sliders| sliders.borrow_mut().clear());
    drop(host);
    assert_eq!(
        Rc::strong_count(&local_b),
        1,
        "destroying the host releases its subscriptions"
    );
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathOptionalScopeHost {
    #[prop]
    local: Option<Rc<OwnerPathLevel>>,

    body: view! {
        VerticalLayout {
            EnvironmentScope {
                owner_path_level_key?: local

                OwnerPathScopedReader { slot: 130 }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathOptionalScopeHost {}

#[test]
fn an_optional_environment_scope_override_can_be_added_and_cleared_live() {
    let environment = elwindui::core::environment::application_environment();
    let inherited = OwnerPathLevel::new();
    inherited.set_level(1.0);
    environment.set::<OwnerPathLevelKey>(Rc::clone(&inherited));
    let host = OwnerPathOptionalScopeHost::new();
    assert_eq!(probe_value(130), "1", "no override: the inherited value");

    // First override after the subtree subscribed.
    let local = OwnerPathLevel::new();
    local.set_level(2.0);
    host.set_local(Some(Rc::clone(&local)));
    assert_eq!(probe_value(130), "2");
    user_sets(&scoped_slider(130), 3.0);
    assert_eq!(
        (local.level(), inherited.level()),
        (3.0, 1.0),
        "TwoWay writes the override"
    );
    let before = probe_updates(130);
    inherited.set_level(9.0);
    assert_eq!(
        probe_updates(130),
        before,
        "the shadowed inherited value does not reach it"
    );

    // Clearing returns to the inherited value, which is followed again; the override goes stale.
    host.set_local(None);
    assert_eq!(probe_value(130), "9");
    let before = probe_updates(130);
    local.set_level(5.0);
    assert_eq!(
        probe_updates(130),
        before,
        "the cleared override no longer reaches it"
    );
    inherited.set_level(4.0);
    assert_eq!(probe_value(130), "4");
    user_sets(&scoped_slider(130), 6.0);
    assert_eq!(
        (inherited.level(), local.level()),
        (6.0, 5.0),
        "TwoWay writes the inherited owner"
    );

    SCOPED_SLIDERS.with(|sliders| sliders.borrow_mut().clear());
    drop(host);
    assert_eq!(Rc::strong_count(&local), 1);
}

// --- receivers: with children, inside an EnvironmentScope, as a single content --------------------

thread_local! {
    static REBUILD_COUNTER_MOUNTS: Cell<u32> = const { Cell::new(0) };
    static SCOPED_EDITOR_MOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathRebuildCounter {
    body: view! {
        on_mount {
            REBUILD_COUNTER_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        TextBlock { text: "counter" }
    },
}

#[elwindui::component]
impl OwnerPathRebuildCounter {}

/// A receiver whose content is authored by its user (it has child elements).
#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathFrame {
    #[bindable]
    doc: Rc<OwnerPathDocument>,
}

#[elwindui::component]
impl OwnerPathFrame {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathReceiverWithChildrenView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        VerticalLayout {
            if let Some(doc) = shell.selected {
                VerticalLayout {
                    OwnerPathToolBar {}
                    OwnerPathFrame {
                        doc: doc
                        OwnerPathRebuildCounter {}
                        OwnerPathProbe { slot: 140, value: doc.title }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathReceiverWithChildrenView {}

#[test]
fn a_receiver_with_child_elements_is_rebuilt_with_its_subtree() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathReceiverWithChildrenView(shell: Rc::clone(&shell)));
    let counters = || REBUILD_COUNTER_MOUNTS.with(Cell::get);
    let toolbars = || NESTED_TOOLBAR_MOUNTS.with(Cell::get);

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!((toolbars(), counters()), (1, 1));
    assert_eq!(probe_value(140), "a");
    a.set_title("a, edited".to_string());
    assert_eq!(
        probe_value(140),
        "a, edited",
        "the subtree reads the binding live"
    );

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(
        (toolbars(), counters()),
        (1, 2),
        "the receiver and its own subtree are rebuilt; the sibling toolbar is kept"
    );
    assert_eq!(probe_value(140), "b");
    let before = probe_updates(140);
    a.set_title("stale".to_string());
    assert_eq!(probe_updates(140), before);
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(counters(), 2, "the same Rc does not rebuild");
    drop(view);
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathScopedEditor {
    #[bindable]
    document: Rc<OwnerPathDocument>,
    #[environment(owner_path_level_key)]
    injected: Rc<OwnerPathLevel>,

    body: view! {
        on_mount {
            SCOPED_EDITOR_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        OwnerPathProbe { slot: 150, value: format!("{}@{}", document.title, injected.level) }
    },
}

#[elwindui::component]
impl OwnerPathScopedEditor {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathScopedReceiverView {
    #[bindable]
    shell: Rc<OwnerPathShell>,
    #[prop(default = OwnerPathLevel::new())]
    local: Rc<OwnerPathLevel>,

    body: view! {
        VerticalLayout {
            EnvironmentScope {
                owner_path_level_key: local

                VerticalLayout {
                    if let Some(doc) = shell.selected {
                        OwnerPathToolBar {}
                        OwnerPathScopedEditor { document: doc }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathScopedReceiverView {}

#[test]
fn a_receiver_inside_an_environment_scope_is_rebuilt_and_keeps_the_scope() {
    let environment = elwindui::core::environment::application_environment();
    let inherited = OwnerPathLevel::new();
    inherited.set_level(1.0);
    environment.set::<OwnerPathLevelKey>(Rc::clone(&inherited));
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathScopedReceiverView(shell: Rc::clone(&shell)));
    view.local().set_level(7.0);
    let editors = || SCOPED_EDITOR_MOUNTS.with(Cell::get);
    let toolbars = || NESTED_TOOLBAR_MOUNTS.with(Cell::get);

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(
        probe_value(150),
        "a@7",
        "the receiver mounts against the scope's Environment"
    );
    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!((toolbars(), editors()), (1, 2));
    assert_eq!(
        probe_value(150),
        "b@7",
        "the rebuilt receiver keeps the scope's Environment"
    );
    view.local().set_level(8.0);
    assert_eq!(probe_value(150), "b@8");
    drop(view);
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathScalarReceiverView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        VerticalLayout {
            if let Some(doc) = shell.selected {
                OwnerPathToolBar {}
                ContentControl {
                    OwnerPathDocumentEditor { document: doc }
                }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathScalarReceiverView {}

#[test]
fn a_receiver_that_is_the_single_content_of_its_parent_is_rebuilt() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathScalarReceiverView(shell: Rc::clone(&shell)));
    let editors = || NESTED_EDITOR_MOUNTS.with(Cell::get);
    let unmounted = || NESTED_EDITOR_UNMOUNTS.with(Cell::get);
    let toolbars = || NESTED_TOOLBAR_MOUNTS.with(Cell::get);

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!((toolbars(), editors(), unmounted()), (1, 1, 0));
    assert_eq!(probe_value(90), "a");
    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!((toolbars(), editors(), unmounted()), (1, 2, 1));
    assert_eq!(probe_value(90), "b");
    drop(view);
}

#[elwindui::component(inherits ContentControl)]
struct OwnerPathTemplatedReceiversHost {
    #[bindable]
    shell: Rc<OwnerPathShell>,
    #[prop(default = OwnerPathLevel::new())]
    local: Rc<OwnerPathLevel>,

    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            if let Some(doc) = shell.selected {
                VerticalLayout {
                    OwnerPathToolBar {}
                    OwnerPathFrame {
                        doc: doc
                        OwnerPathRebuildCounter {}
                        OwnerPathProbe { slot: 160, value: doc.title }
                    }
                    ContentControl {
                        OwnerPathDocumentEditor { document: doc }
                    }
                }
            }
            EnvironmentScope {
                owner_path_level_key: local

                VerticalLayout {
                    if let Some(scoped) = shell.selected {
                        OwnerPathScopedEditor { document: scoped }
                    }
                }
            }
        }
    }),
}

#[elwindui::component]
impl OwnerPathTemplatedReceiversHost {}

#[test]
fn every_receiver_shape_is_rebuilt_inside_a_control_template() {
    let shell = OwnerPathShell::new();
    let host = elwindui::new!(OwnerPathTemplatedReceiversHost(shell: Rc::clone(&shell)));
    host.local().set_level(3.0);
    assert!(elwindui::core::ui::UIElementExt::apply_template(&*host));
    let counters = || REBUILD_COUNTER_MOUNTS.with(Cell::get);
    let editors = || NESTED_EDITOR_MOUNTS.with(Cell::get);
    let scoped = || SCOPED_EDITOR_MOUNTS.with(Cell::get);
    let toolbars = || NESTED_TOOLBAR_MOUNTS.with(Cell::get);

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!((toolbars(), counters(), editors(), scoped()), (1, 1, 1, 1));
    assert_eq!(
        (probe_value(160), probe_value(90)),
        ("a".to_string(), "a".to_string())
    );
    assert_eq!(probe_value(150), "a@3");

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    assert_eq!(
        (toolbars(), counters(), editors(), scoped()),
        (1, 2, 2, 2),
        "every receiver is rebuilt; the toolbar sibling is kept"
    );
    assert_eq!(
        (probe_value(160), probe_value(90)),
        ("b".to_string(), "b".to_string())
    );
    assert_eq!(
        probe_value(150),
        "b@3",
        "the scoped receiver keeps the scope's Environment"
    );
    host.unmount();
}

// --- parent-facing semantics of a rebuilt receiver -------------------------------------------------

use elwindui::core::layout::GridLength;

/// The Grid children that are a `T`, with their `Grid::row`/`Grid::column` attached values.
fn grid_children_of<T: 'static>(grid: &dyn elwindui::core::ui::UIElementExt) -> Vec<(i32, i32)> {
    use elwindui::core::ui::UIElementExt as _;
    grid.visual_children()
        .iter()
        .filter(|child| child.as_any().downcast_ref::<T>().is_some())
        .map(|child| {
            let element = child.as_ui_element();
            (
                element.get_attached("Grid", "row", 0i32),
                element.get_attached("Grid", "column", 0i32),
            )
        })
        .collect()
}

fn grid_child<T: 'static>(
    grid: &dyn elwindui::core::ui::UIElementExt,
) -> Option<Rc<dyn elwindui::core::ui::UIElementExt>> {
    grid.visual_children()
        .into_iter()
        .find(|child| child.as_any().downcast_ref::<T>().is_some())
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathGridReceiverView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        #[id("grid")]
        let grid = Grid {
            rows: [GridLength::Star(1.0), GridLength::Star(1.0)],
            columns: [GridLength::Star(1.0), GridLength::Star(1.0)],

            OwnerPathToolBar { Grid::row: 0, Grid::column: 0 }
            if let Some(doc) = shell.selected {
                OwnerPathFrame {
                    doc: doc,
                    Grid::row: 1,
                    Grid::column: 1,
                    OwnerPathRebuildCounter {}
                    OwnerPathProbe { slot: 170, value: doc.title }
                }
            }
        };

        VerticalLayout { grid }
    },
}

#[elwindui::component]
impl OwnerPathGridReceiverView {}

#[test]
fn a_rebuilt_receiver_with_children_stays_the_direct_grid_child_in_its_cell() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathGridReceiverView(shell: Rc::clone(&shell)));
    let grid = view.grid();
    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(
        grid_children_of::<OwnerPathFrame>(&*grid),
        [(1, 1)],
        "the receiver itself is the Grid child and carries its attached cell"
    );
    let toolbar = grid_child::<OwnerPathToolBar>(&*grid).expect("toolbar");
    let before = grid_child::<OwnerPathFrame>(&*grid).expect("receiver");

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    let after = grid_child::<OwnerPathFrame>(&*grid).expect("rebuilt receiver");
    assert!(!Rc::ptr_eq(&before, &after), "the receiver was rebuilt");
    assert_eq!(
        grid_children_of::<OwnerPathFrame>(&*grid),
        [(1, 1)],
        "still in row 1, column 1"
    );
    assert!(
        Rc::ptr_eq(
            &toolbar,
            &grid_child::<OwnerPathToolBar>(&*grid).expect("toolbar")
        ),
        "the sibling keeps its identity"
    );
    assert_eq!(probe_value(170), "b");
    drop(view);
}

#[elwindui::component(inherits ContentControl)]
struct OwnerPathTemplatedGridReceiverHost {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    template: template_view!(|templated_parent: Self| {
        Grid {
            rows: [GridLength::Star(1.0), GridLength::Star(1.0)],
            columns: [GridLength::Star(1.0), GridLength::Star(1.0)],

            OwnerPathToolBar { Grid::row: 0, Grid::column: 0 }
            if let Some(doc) = shell.selected {
                OwnerPathFrame {
                    doc: doc,
                    Grid::row: 1,
                    Grid::column: 1,
                    OwnerPathProbe { slot: 171, value: doc.title }
                }
            }
        }
    }),
}

#[elwindui::component]
impl OwnerPathTemplatedGridReceiverHost {}

#[test]
fn a_rebuilt_receiver_keeps_its_grid_cell_inside_a_control_template() {
    let shell = OwnerPathShell::new();
    let host = elwindui::new!(OwnerPathTemplatedGridReceiverHost(shell: Rc::clone(&shell)));
    assert!(elwindui::core::ui::UIElementExt::apply_template(&*host));
    let grid = elwindui::core::ui::UIElementExt::visual_children(&*host)
        .into_iter()
        .find(|child| {
            child
                .as_any()
                .downcast_ref::<elwindui::ui::Grid>()
                .is_some()
        })
        .expect("the template root is the Grid");
    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(grid_children_of::<OwnerPathFrame>(&*grid), [(1, 1)]);
    let before = grid_child::<OwnerPathFrame>(&*grid).expect("receiver");
    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    let after = grid_child::<OwnerPathFrame>(&*grid).expect("rebuilt receiver");
    assert!(!Rc::ptr_eq(&before, &after));
    assert_eq!(grid_children_of::<OwnerPathFrame>(&*grid), [(1, 1)]);
    assert_eq!(probe_value(171), "b");
    host.unmount();
}

// --- an ordinary mutable prop is not a fixed input ------------------------------------------------

thread_local! {
    static PROP_RECEIVER_MOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathPropReceiver {
    #[prop(default = OwnerPathDocument::new())]
    doc: Rc<OwnerPathDocument>,

    body: view! {
        on_mount {
            PROP_RECEIVER_MOUNTS.with(|mounts| mounts.set(mounts.get() + 1));
        }
        TextBlock { text: "prop receiver" }
    },
}

#[elwindui::component]
impl OwnerPathPropReceiver {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathPropReceiverView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        #[id("receiver")]
        let receiver = OwnerPathPropReceiver { doc: doc };

        VerticalLayout {
            if let Some(doc) = shell.selected {
                VerticalLayout { receiver }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathPropReceiverView {}

#[test]
fn a_binding_passed_to_an_ordinary_mutable_prop_updates_it_without_rebuilding() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathPropReceiverView(shell: Rc::clone(&shell)));
    let receiver = view.receiver();
    let mounts = || PROP_RECEIVER_MOUNTS.with(Cell::get);
    let a = OwnerPathDocument::new();
    shell.set_selected(Some(Rc::clone(&a)));
    assert!(Rc::ptr_eq(&receiver.doc(), &a));
    let b = OwnerPathDocument::new();
    shell.set_selected(Some(Rc::clone(&b)));
    assert!(
        Rc::ptr_eq(&receiver.doc(), &b),
        "the prop follows the binding"
    );
    assert!(
        Rc::ptr_eq(&receiver, &view.receiver()),
        "the element is not rebuilt"
    );
    assert_eq!(mounts(), 1);
    drop(view);
}

// --- a rebuilt receiver whose children hold dynamic regions and `let` references ------------------

fn count_children_of<T: 'static>(element: &dyn elwindui::core::ui::UIElementExt) -> usize {
    element
        .visual_children()
        .iter()
        .filter(|child| child.as_any().downcast_ref::<T>().is_some())
        .count()
}

fn holds_child(
    element: &dyn elwindui::core::ui::UIElementExt,
    child: &Rc<dyn elwindui::core::ui::UIElementExt>,
) -> bool {
    element
        .visual_children()
        .iter()
        .any(|candidate| Rc::ptr_eq(candidate, child))
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathDynamicReceiverView {
    #[bindable]
    shell: Rc<OwnerPathShell>,
    #[bindable]
    list: Rc<OwnerPathRows>,

    body: view! {
        #[id("shared")]
        let shared = OwnerPathRebuildCounter {};

        #[id("grid")]
        let grid = Grid {
            rows: [GridLength::Star(1.0), GridLength::Star(1.0)],
            columns: [GridLength::Star(1.0), GridLength::Star(1.0)],

            OwnerPathToolBar { Grid::row: 0, Grid::column: 0 }
            if let Some(doc) = shell.selected {
                OwnerPathFrame {
                    doc: doc,
                    Grid::row: 1,
                    Grid::column: 1,
                    shared
                    if shell.extra {
                        OwnerPathProbe { slot: 180, value: doc.title }
                    }
                    for row in list.rows {
                        OwnerPathProbe { slot: 181, value: row.document.title }
                    }
                }
            }
        };

        VerticalLayout { grid }
    },
}

#[elwindui::component]
impl OwnerPathDynamicReceiverView {}

#[test]
fn a_rebuilt_receiver_with_dynamic_children_is_placed_in_its_cell_itself() {
    let shell = OwnerPathShell::new();
    let list = OwnerPathRows::new();
    let first_row = OwnerPathRow::new();
    first_row.document().set_title("row 1".to_string());
    list.set_rows(vec![Rc::clone(&first_row)]);
    let view = elwindui::new!(
        OwnerPathDynamicReceiverView(shell: Rc::clone(&shell), list: Rc::clone(&list))
    );
    let grid = view.grid();
    let shared: Rc<dyn elwindui::core::ui::UIElementExt> = view.shared();

    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    assert_eq!(
        grid_children_of::<OwnerPathFrame>(&*grid),
        [(1, 1)],
        "the receiver itself is the Grid child, in row 1, column 1"
    );
    let toolbar = grid_child::<OwnerPathToolBar>(&*grid).expect("toolbar");
    let before = grid_child::<OwnerPathFrame>(&*grid).expect("receiver");
    assert!(
        holds_child(&*before, &shared),
        "the `let` child is in the receiver"
    );
    assert_eq!(
        count_children_of::<OwnerPathProbe>(&*before),
        1,
        "the `for` row only"
    );
    assert_eq!(probe_value(181), "row 1");

    shell.set_extra(true);
    assert_eq!(count_children_of::<OwnerPathProbe>(&*before), 2);
    assert_eq!(probe_value(180), "a");

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    let after = grid_child::<OwnerPathFrame>(&*grid).expect("rebuilt receiver");
    assert!(!Rc::ptr_eq(&before, &after), "the receiver was rebuilt");
    assert_eq!(
        grid_children_of::<OwnerPathFrame>(&*grid),
        [(1, 1)],
        "the rebuilt receiver is again the Grid child in its cell"
    );
    assert!(
        Rc::ptr_eq(
            &toolbar,
            &grid_child::<OwnerPathToolBar>(&*grid).expect("toolbar")
        ),
        "the sibling keeps its identity"
    );
    assert!(
        holds_child(&*after, &shared),
        "the same `let` instance moved to the new receiver"
    );
    assert!(!holds_child(&*before, &shared), "and left the old receiver");
    assert_eq!(
        count_children_of::<OwnerPathProbe>(&*after),
        2,
        "the new receiver's `if` and `for` regions are initialized"
    );
    assert_eq!(
        count_children_of::<OwnerPathProbe>(&*before),
        0,
        "the old receiver's regions were released"
    );
    assert_eq!(probe_value(180), "b");

    shell.set_extra(false);
    assert_eq!(count_children_of::<OwnerPathProbe>(&*after), 1);
    let second_row = OwnerPathRow::new();
    second_row.document().set_title("row 2".to_string());
    list.set_rows(vec![Rc::clone(&first_row), Rc::clone(&second_row)]);
    assert_eq!(count_children_of::<OwnerPathProbe>(&*after), 2);
    assert_eq!(probe_value(181), "row 2");

    shell.set_selected(None);
    assert!(grid_child::<OwnerPathFrame>(&*grid).is_none());
    assert!(
        !holds_child(&*after, &shared),
        "a receiver that went away gives the `let` instance back"
    );
    shell.set_selected(Some(Rc::clone(&a)));
    let again = grid_child::<OwnerPathFrame>(&*grid).expect("receiver for a");
    assert!(holds_child(&*again, &shared));
    assert_eq!(grid_children_of::<OwnerPathFrame>(&*grid), [(1, 1)]);
    drop(view);
}

#[elwindui::component(inherits ContentControl)]
struct OwnerPathTemplatedDynamicReceiverHost {
    #[bindable]
    shell: Rc<OwnerPathShell>,
    #[bindable]
    list: Rc<OwnerPathRows>,

    template: template_view!(|templated_parent: Self| {
        Grid {
            rows: [GridLength::Star(1.0), GridLength::Star(1.0)],
            columns: [GridLength::Star(1.0), GridLength::Star(1.0)],

            OwnerPathToolBar { Grid::row: 0, Grid::column: 0 }
            if let Some(doc) = shell.selected {
                OwnerPathFrame {
                    doc: doc,
                    Grid::row: 1,
                    Grid::column: 1,
                    if shell.extra {
                        OwnerPathProbe { slot: 182, value: doc.title }
                    }
                    for row in list.rows {
                        OwnerPathProbe { slot: 183, value: row.document.title }
                    }
                }
            }
        }
    }),
}

#[elwindui::component]
impl OwnerPathTemplatedDynamicReceiverHost {}

#[test]
fn a_rebuilt_receiver_with_dynamic_children_is_placed_in_its_cell_inside_a_control_template() {
    let shell = OwnerPathShell::new();
    let list = OwnerPathRows::new();
    let row = OwnerPathRow::new();
    row.document().set_title("row".to_string());
    list.set_rows(vec![Rc::clone(&row)]);
    let host = elwindui::new!(
        OwnerPathTemplatedDynamicReceiverHost(shell: Rc::clone(&shell), list: Rc::clone(&list))
    );
    assert!(elwindui::core::ui::UIElementExt::apply_template(&*host));
    let grid = elwindui::core::ui::UIElementExt::visual_children(&*host)
        .into_iter()
        .find(|child| {
            child
                .as_any()
                .downcast_ref::<elwindui::ui::Grid>()
                .is_some()
        })
        .expect("the template root is the Grid");
    let a = OwnerPathDocument::new();
    a.set_title("a".to_string());
    shell.set_selected(Some(Rc::clone(&a)));
    shell.set_extra(true);
    assert_eq!(grid_children_of::<OwnerPathFrame>(&*grid), [(1, 1)]);
    let toolbar = grid_child::<OwnerPathToolBar>(&*grid).expect("toolbar");
    let before = grid_child::<OwnerPathFrame>(&*grid).expect("receiver");
    assert_eq!(count_children_of::<OwnerPathProbe>(&*before), 2);

    let b = OwnerPathDocument::new();
    b.set_title("b".to_string());
    shell.set_selected(Some(Rc::clone(&b)));
    let after = grid_child::<OwnerPathFrame>(&*grid).expect("rebuilt receiver");
    assert!(!Rc::ptr_eq(&before, &after));
    assert_eq!(grid_children_of::<OwnerPathFrame>(&*grid), [(1, 1)]);
    assert!(Rc::ptr_eq(
        &toolbar,
        &grid_child::<OwnerPathToolBar>(&*grid).expect("toolbar")
    ));
    assert_eq!(count_children_of::<OwnerPathProbe>(&*after), 2);
    assert_eq!(count_children_of::<OwnerPathProbe>(&*before), 0);
    assert_eq!(
        (probe_value(182), probe_value(183)),
        ("b".to_string(), "row".to_string())
    );

    shell.set_extra(false);
    assert_eq!(count_children_of::<OwnerPathProbe>(&*after), 1);
    host.unmount();
}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathScalarRefReceiverView {
    #[bindable]
    shell: Rc<OwnerPathShell>,

    body: view! {
        #[id("shared")]
        let shared = OwnerPathRebuildCounter {};

        #[id("column")]
        let column = VerticalLayout {
            OwnerPathToolBar {}
            if let Some(doc) = shell.selected {
                OwnerPathFrame {
                    doc: doc,
                    ContentControl { shared }
                }
            }
        };

        VerticalLayout { column }
    },
}

#[elwindui::component]
impl OwnerPathScalarRefReceiverView {}

#[test]
fn a_let_reference_moves_between_single_content_hosts_of_rebuilt_receivers() {
    let shell = OwnerPathShell::new();
    let view = elwindui::new!(OwnerPathScalarRefReceiverView(shell: Rc::clone(&shell)));
    let column = view.column();
    let shared: Rc<dyn elwindui::core::ui::UIElementExt> = view.shared();
    // Whether the frame's single-content host currently holds `shared` (a torn-down old receiver
    // has no content host left).
    let hosts_shared = |frame: &Rc<dyn elwindui::core::ui::UIElementExt>| {
        let Some(host) = frame
            .visual_children()
            .into_iter()
            .find(|child| child.type_name().ends_with("ContentControl"))
        else {
            return false;
        };
        holds_child(&*host, &shared)
            || shared
                .parent()
                .is_some_and(|parent| Rc::ptr_eq(&parent, &host))
    };
    shell.set_selected(Some(OwnerPathDocument::new()));
    let before = grid_child::<OwnerPathFrame>(&*column).expect("receiver");
    assert!(hosts_shared(&before));

    shell.set_selected(Some(OwnerPathDocument::new()));
    let after = grid_child::<OwnerPathFrame>(&*column).expect("rebuilt receiver");
    assert!(!Rc::ptr_eq(&before, &after));
    assert!(
        hosts_shared(&after),
        "the same `let` instance is the new receiver's content"
    );
    assert!(!hosts_shared(&before), "and no longer the old receiver's");
    drop(view);
}
