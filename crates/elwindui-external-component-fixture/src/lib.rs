//! A real external generated-component crate used by the facade's downstream DSL regressions.
//!
//! The fixture intentionally depends on `elwindui` under its real crate name and exports its
//! generated component types under a separate crate name. Consumer tests therefore exercise the
//! same qualified path and defining-crate props-macro boundary as an application that depends on
//! both crates.

#![allow(non_camel_case_types, non_snake_case)]

use std::rc::Rc;

use elwindui::component;

/// A plain struct whose fields a `view!` of another crate reads (Issue #468).
#[elwindui::dsl_struct]
#[derive(Clone)]
pub struct ExternalRow {
    pub name: String,
    pub open: bool,
}

/// An external component with an owned public property and inherited scalar content.
#[component(inherits ContentControl)]
pub struct ExternalProbeItem {
    #[prop(default = String::new())]
    title: String,
    #[prop(default = true)]
    closable: bool,
    template: template_view!(|templated_parent: Self| { TextBlock { text: title } }),
}

#[component]
impl ExternalProbeItem {}

/// An external component with a public content collection and a writable/two-way property.
#[component(inherits Control)]
#[content(children)]
pub struct ExternalProbeTabs {
    #[prop(default = Vec::new())]
    children: Vec<Rc<ExternalProbeItem>>,
    #[prop(default = 0)]
    #[two_way]
    selected_index: usize,
    #[state(default = None)]
    selected_index_callback: Option<Rc<dyn Fn(usize)>>,
    #[computed(expr = children.len())]
    child_count: usize,
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: format!("{}", child_count),
        }
    }),
}

#[component]
impl ExternalProbeTabs {}

impl ExternalProbeTabs {
    /// Simulates a user-driven selection and invokes the callback installed by a two-way DSL
    /// binding.
    pub fn select_index(&self, index: usize) {
        self.set_selected_index(index);
        if let Some(callback) = self.selected_index_callback() {
            callback(index);
        }
    }

    /// Public callback surface used by the generated external shape's `@set_on_change` arm.
    pub fn set_on_selected_index_change(&self, callback: Box<dyn Fn(usize)>) {
        self.set_selected_index_callback(Some(Rc::new(callback)));
    }
}

/// An external component whose public shape deliberately exercises each generated property
/// category used by downstream DSL construction. Its `deferred` field is an unreferenced
/// `Option<String>` Prop with full Option storage/getter/setter semantics.
#[component(inherits Control)]
pub struct ExternalShapeProbe {
    #[prop(default = 0)]
    count: usize,
    #[prop(default = None)]
    optional: Option<String>,
    #[prop]
    deferred: Option<String>,
    #[computed(expr = count)]
    computed_value: usize,
    #[state(default = String::from("private"))]
    private_state: String,
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: format!("{}", computed_value),
        }
    }),
}

#[component]
impl ExternalShapeProbe {}

/// An external component whose constructor contains required values in declaration order while
/// still exposing a required mutable `Prop` after construction.
#[component(inherits Control)]
pub struct RequiredExternalCard {
    #[param]
    title: String,
    #[param]
    count: usize,
    #[param]
    optional: Option<String>,
    #[param(default = 5)]
    fixed: usize,
    #[param(default = None)]
    defaulted_optional: Option<String>,
    #[prop(default = String::from("none"))]
    optional_fallback: String,
    #[prop]
    mutable_label: String,
    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            TextBlock { text: title }
            match optional {
                None => {
                    TextBlock { text: "optional absent" }
                }
                Some(_) => {
                    TextBlock { text: "optional present" }
                }
            }
            TextBlock { text: mutable_label }
        }
    }),
}

#[component]
impl RequiredExternalCard {}

/// An external component whose bare Vec content is a normal mutable Prop. Bare content is supplied
/// through the constructor ABI's pre-mount initialization protocol, but it is not a constructor
/// parameter (the public contract keeps Prop-backed content out of the fixed constructor).
#[component(inherits Control)]
#[content(children)]
pub struct RequiredExternalTabs {
    #[prop]
    children: Vec<Rc<ExternalProbeItem>>,
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "required external tabs",
        }
    }),
}

#[component]
impl RequiredExternalTabs {}

/// A generated Vec-backed content owner used by the inherited-content capability probe.
#[component(inherits Control)]
#[content(children)]
pub struct BaseExternalTabs {
    #[prop(default = Vec::new())]
    children: Vec<Rc<ExternalProbeItem>>,
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "base external tabs",
        }
    }),
}

#[component]
impl BaseExternalTabs {}

/// Inherits the generated Vec content shape without redeclaring `children`.
#[component(inherits crate::BaseExternalTabs)]
pub struct DerivedExternalTabs {
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "derived external tabs",
        }
    }),
}

#[component]
impl DerivedExternalTabs {}

/// A nested-module component used to prove that the exported props macro stays at the defining
/// crate root while construction and extension-trait paths retain the authored module path.
pub mod nested {
    use super::*;

    #[component(inherits Control)]
    pub struct NestedExternalProbe {
        #[param]
        label: String,
        template: template_view!(|templated_parent: Self| { TextBlock { text: label } }),
    }

    #[component]
    impl NestedExternalProbe {}
}

/// Issue #445: a base that lives in a submodule and is deliberately not re-exported at the crate
/// root, so a downstream derived Component proves the accessors resolve through the module path.
pub mod nested_base {
    use super::*;

    #[component(inherits VerticalLayout)]
    pub struct ExternalNestedBase {
        #[prop(default = String::from("nested"))]
        heading: String,
        body: view! {
            TextBlock { text: heading }
        },
    }

    #[component]
    impl ExternalNestedBase {}
}

/// Issue #166: an external base whose writable Prop and ancestor-private `#[state]` a downstream
/// derived Component's own view addresses by bare name.
#[component(inherits VerticalLayout)]
pub struct ExternalInheritBase {
    #[prop(default = String::from("external-before"))]
    heading: String,
    #[state(default = 7)]
    secret: i32,
    body: view! {
        TextBlock { text: format!("{heading}:{secret}") }
    },
}

#[component]
impl ExternalInheritBase {}

/// Issue #166: a view-less middle ancestor in the defining crate; `heading` stays declared only on
/// `ExternalInheritBase`, two hops above a downstream leaf.
#[component(inherits VerticalLayout)]
pub struct ExternalDescribed {
    #[prop(default = 1)]
    cells: i32,
}

#[component]
impl ExternalDescribed {
    #[overridable]
    fn describe(&self, mark: &str) -> String {
        format!("{}{mark}", self.name())
    }

    #[overridable]
    fn name(&self) -> String {
        "external".to_string()
    }
}

#[component(inherits crate::ExternalInheritBase)]
pub struct ExternalInheritMiddle {
    #[prop(default = 0)]
    middle_only: i32,
}

#[component]
impl ExternalInheritMiddle {}

/// Issue #166 (A2): an external shape-composed base with required constructor inputs, so a
/// downstream derived Component with its own view proves they are auto-forwarded across crates.
#[component(inherits VerticalLayout)]
pub struct ExternalRequiredBase {
    #[param]
    title: String,
    #[param]
    count: usize,
    body: view! {
        TextBlock { text: format!("{title}:{count}") }
    },
}

#[component]
impl ExternalRequiredBase {}

/// Issue #166 (A2): a derived Component with its own view in the defining crate that leaves
/// `ExternalRequiredBase`'s required inputs to auto-forwarding and adds one of its own, so a
/// downstream crate inherits a two-level chain of required inputs.
#[component(inherits crate::ExternalRequiredBase)]
pub struct ExternalRequiredMiddle {
    #[param]
    suffix: String,
    body: view! {
        TextBlock { text: format!("{title}{suffix}") }
    },
}

#[component]
impl ExternalRequiredMiddle {}

/// Issue #166 (A2): an external shape-composed base with a required input next to an ordinary
/// Prop and a defaulted Param, so a downstream derived root that sets the latter two proves they are
/// still applied when the base is constructed through its constructor ABI.
#[component(inherits VerticalLayout)]
pub struct ExternalDefaultsBase {
    #[param]
    title: String,
    #[prop(default = false)]
    flag: bool,
    #[param(default = 1)]
    step: i32,
    #[prop(default = String::new())]
    note: String,
    body: view! {
        TextBlock { text: format!("{title}:{flag}:{step}{note}") }
    },
}

#[component]
impl ExternalDefaultsBase {}

/// Issue #166 (A2): a middle level with its own view that references none of
/// `ExternalDefaultsBase`'s ordinary Props or defaulted Params, so a downstream leaf's root values
/// for them must still reach the base two hops up.
#[component(inherits crate::ExternalDefaultsBase)]
pub struct ExternalDefaultsMiddle {
    body: view! {
        TextBlock { text: "defaults middle" }
    },
}

#[component]
impl ExternalDefaultsMiddle {}

/// Issue #166 (A2): a Component and a required input whose names contain `__`, so the
/// required-input type alias naming must stay unambiguous for a downstream derived Component.
#[component(inherits VerticalLayout)]
pub struct Odd__Name {
    #[param]
    item__id: String,
    body: view! {
        TextBlock { text: format!("odd {item__id}") }
    },
}

#[component]
impl Odd__Name {}

/// Issue #166 (A2): an external base with defaulted `Option<String>` and `String` Params, so a
/// downstream derived root's `label: "x"` and `caption: "c"` prove the value is converted for
/// the declared type (`Some("x".to_string())`, `"c".to_string()`).
#[component(inherits VerticalLayout)]
pub struct ExternalOptionalBase {
    #[param(default = None)]
    label: Option<String>,
    #[param(default = String::from("none"))]
    caption: String,
    body: view! {
        TextBlock { text: format!("{label:?}:{caption}") }
    },
}

#[component]
impl ExternalOptionalBase {}

/// PR #312 contract v3 (T8): a class-backed (hand-written storage) middle level over a generated
/// base with a required input, which it publishes as its own constructor input.
#[component(inherits crate::ExternalDefaultsBase)]
#[prop(badge: String)]
#[constructor_inputs(title)]
pub struct ExternalRawMiddle {
    badge: std::cell::RefCell<String>,
}

#[component]
impl ExternalRawMiddle {
    fn set_badge(&self, badge: &str) {
        *self.badge.borrow_mut() = badge.to_string();
    }

    #[inherent]
    pub fn current_badge(&self) -> String {
        self.badge.borrow().clone()
    }

    fn construct(title: String) -> Self {
        Self {
            base: ExternalDefaultsBase::construct(title),
            badge: std::cell::RefCell::new(String::new()),
        }
    }
}

/// Issue #313 review A1: a class-backed middle whose only class-shape marker is
/// `#[constructor_inputs]` (publishing its generated base's required input), so a downstream
/// generated Component forwards that input through it.
#[component(inherits crate::ExternalDefaultsBase)]
#[constructor_inputs(title)]
pub struct ExternalInputsOnlyMiddle {
    title: std::cell::RefCell<String>,
}

#[component]
impl ExternalInputsOnlyMiddle {
    #[inherent]
    pub fn current_title(&self) -> String {
        self.title.borrow().clone()
    }

    fn construct(title: String) -> Self {
        Self {
            base: ExternalDefaultsBase::construct(title.clone()),
            title: std::cell::RefCell::new(title),
        }
    }
}

/// Issue #138: a store declared in another crate, referenced from a downstream `view!` as
/// `elwindui_external_component_fixture::ExternalCounterStore::instance().count`.
#[elwindui::store]
mod external_counter_store {
    pub struct ExternalCounterStore {
        #[observable(default = 0i32)]
        count: i32,
    }
}

/// Issue #462: a template component whose settings read its own defaulted fields.
#[component(inherits Control)]
pub struct ExternalSummaryBase {
    #[prop(default = String::from("base"))]
    summary: String,
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl ExternalSummaryBase {}

#[component(inherits crate::ExternalSummaryBase)]
pub struct ExternalSummaryCard {
    #[param(default = String::from("heading"))]
    heading: String,
    #[param(default = 1.0)]
    tall: f32,
    body: view! { summary: heading height: tall },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl ExternalSummaryCard {}

/// Issue #464: a model that a base in this crate observes for its derived Components.
#[elwindui::viewmodel]
mod external_entry {
    pub struct ExternalEntry {
        #[observable(default = String::from("init"))]
        label: String,
        #[observable(default = false)]
        open: bool,
        #[observable(default = vec![1])]
        lines: Vec<i32>,
    }
}

/// Issue #464: a base with one input of every kind.
#[component(inherits VerticalLayout)]
pub struct ExternalEntryBase {
    #[bindable]
    entry: Rc<ExternalEntry>,
    #[param]
    mark: Option<String>,
    #[param(default = 1)]
    size: i32,
    #[prop(default = String::from("-"))]
    note: String,
    #[prop(default = None)]
    tail: Option<String>,
    body: view! {
        TextBlock { text: format!("{}/{mark:?}/{size}/{note}/{tail:?}", entry.label) }
    },
}

#[component]
impl ExternalEntryBase {}

/// Issue #464: a second level, which sets one of the inherited inputs.
#[component(inherits crate::ExternalEntryBase)]
pub struct ExternalEntryCard {
    #[prop(default = String::from("card"))]
    title: String,
    body: view! { note: title },
}

#[component]
impl ExternalEntryCard {}

/// Issue #464: a level that sets the inherited model itself, so a derived Component cannot.
#[component(inherits crate::ExternalEntryBase)]
pub struct ExternalOwnEntryCard {
    #[bindable]
    own_entry: Rc<ExternalEntry>,
    body: view! { entry: own_entry mark: "own" },
}

#[component]
impl ExternalOwnEntryCard {}

/// Issue #468: `#[computed]` fields that a derived Component in another crate reads and overrides.
#[component(inherits VerticalLayout)]
pub struct ExternalComputedBase {
    #[prop(default = 1)]
    amount: i32,
    #[computed(expr = amount + 1)]
    total: i32,
    #[computed(expr = format!("total {total}"))]
    caption: String,
    body: view! {
        TextBlock { text: caption }
    },
}

#[component]
impl ExternalComputedBase {}

/// An override in the middle of the chain.
#[component(inherits crate::ExternalComputedBase)]
pub struct ExternalComputedMiddle {
    #[prop(default = 10)]
    factor: i32,
    #[overrides]
    #[computed(expr = amount * factor)]
    total: i32,
    body: view! {
        TextBlock { text: format!("x{factor}") }
    },
}

#[component]
impl ExternalComputedMiddle {}

/// An enum whose members a `view!` of another crate lists (Issue #468).
#[elwindui::dsl_enum]
pub enum ExternalMode {
    First,
    #[label("the second")]
    Second,
}

/// Issue #143: a public component whose base is in a private module.
mod private_base {
    use super::*;

    #[component(inherits VerticalLayout)]
    pub struct ExternalPrivateBase {
        #[prop(default = 1)]
        depth: i32,
        body: view! {
            TextBlock { text: format!("{depth}") }
        },
    }

    #[component]
    impl ExternalPrivateBase {}
}

pub use private_base::ExternalPrivateBaseExt;

#[component(inherits crate::private_base::ExternalPrivateBase)]
pub struct ExternalOverPrivateBase {}

#[component]
impl ExternalOverPrivateBase {}
