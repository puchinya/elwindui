//! Issue #310 component-level compile fixture: a generated component's `TemplateProperty` bridge
//! exists exactly when its immediate base declares or inherits the `template_properties` class
//! capability, in both the real `generate_view` output and the rust-analyzer component shadow.
//!
//! Every assertion is a `const` evaluated by rustc, and this crate is a workspace member, so the
//! *same* fixtures are compiled by both `cargo check --workspace` and
//! `RUSTFLAGS="--cfg rust_analyzer" cargo check --workspace`. A duplicate bridge would fail to
//! compile (E0119) and a private `#[state]` type reaching a public associated `Value` would fail
//! with E0446. The class-level query (including a class named `Control` without the marker) is in
//! `elwindui-template-capability-class-fixture`; this crate inherits those classes cross-crate.
//! `crates/elwindui/tests/template_capability.rs` adds a further crate hop and runtime checks.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui_template_capability_class_fixture::{
    ControlExt as _, TemplatableExt as _, has_template_capability, has_template_property,
    has_writable_template_property, template_property_key,
};

// ---------------------------------------------------------------------------------------------
// Cross-crate class inheritance: the query forwards through the defining crate's macro re-export.
// ---------------------------------------------------------------------------------------------

/// Two hops below the marker, the last one across a crate boundary.
#[elwindui::class(inherits = elwindui_template_capability_class_fixture::TemplatableChild)]
pub struct CrossCrateTemplatable {}

#[elwindui::class]
impl CrossCrateTemplatable {
    fn construct() -> Self {
        Self {
            base: elwindui_template_capability_class_fixture::TemplatableChild::construct(),
        }
    }
}

/// Below the unmarked class named `Control`, across a crate boundary.
#[elwindui::class(inherits = elwindui_template_capability_class_fixture::UnmarkedChild)]
pub struct CrossCrateUnmarked {}

#[elwindui::class]
impl CrossCrateUnmarked {
    fn construct() -> Self {
        Self {
            base: elwindui_template_capability_class_fixture::UnmarkedChild::construct(),
        }
    }
}

const _: () = assert!(has_template_capability!(
    crate::__elwindui_template_capabilities_CrossCrateTemplatable
));
const _: () = assert!(!has_template_capability!(
    crate::__elwindui_template_capabilities_CrossCrateUnmarked
));
const _: () = assert!(has_template_capability!(
    elwindui_template_capability_class_fixture::__elwindui_template_capabilities_TemplatableGrandChild
));

// ---------------------------------------------------------------------------------------------
// Generated components: the real bridge and the rust-analyzer shadow both gate on the base's query.
// ---------------------------------------------------------------------------------------------

const KEY_CACHE: u64 = template_property_key("cache");
const KEY_CLICKS: u64 = template_property_key("clicks");
const KEY_COUNT: u64 = template_property_key("count");
const KEY_DEPTH: u64 = template_property_key("depth");
const KEY_FIXED: u64 = template_property_key("fixed");
const KEY_FLAGGED: u64 = template_property_key("flagged");
const KEY_LABEL: u64 = template_property_key("label");
const KEY_TITLE: u64 = template_property_key("title");

/// A private type that must never become a public associated `TemplateProperty::Value`.
struct PrivateCache;

/// An ordinary layout (no capability on its chain) with a private-typed `#[state]`: no bridge,
/// and no E0446 under `--cfg rust_analyzer`.
#[elwindui::component(inherits HorizontalLayout)]
pub struct CapabilityLayout {
    #[state(default = None)]
    cache: Option<std::rc::Rc<PrivateCache>>,
    #[prop(default = 0)]
    count: i32,
    body: view! {},
}

#[elwindui::component]
impl CapabilityLayout {}

/// A capability-bearing (Control-derived) component: writable `#[prop]`, read-only `#[state]`,
/// fixed `#[param]`. Its own `template_view!` makes it an explicit-template target.
#[elwindui::component(inherits Control)]
pub struct CapabilityControl {
    #[prop(default = String::new())]
    title: String,
    #[state(default = 0)]
    clicks: i32,
    #[param(default = 1)]
    fixed: i32,
    template: template_view!(|templated_parent: Self| { TextBlock { text: title } }),
}

#[elwindui::component]
impl CapabilityControl {}

/// A user-defined intermediate: its own template bridges its own and inherited properties.
#[elwindui::component(inherits crate::CapabilityControl)]
pub struct CapabilityControlChild {
    #[prop(default = false)]
    flagged: bool,
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: templated_parent.title,
        }
    }),
}

#[elwindui::component]
impl CapabilityControlChild {}

/// A view-less leaf below the intermediate: `generate_component` emits no bridge, and the
/// rust-analyzer shadow must not invent one.
#[elwindui::component(inherits crate::CapabilityControlChild)]
pub struct CapabilityControlLeaf {
    #[prop(default = 0)]
    depth: i32,
}

#[elwindui::component]
impl CapabilityControlLeaf {}

/// An explicit `template_view!` keeps its bridge regardless of the structural query.
#[elwindui::component(inherits Control)]
pub struct CapabilityTemplated {
    #[prop(default = String::new())]
    label: String,
    template: template_view!(|templated_parent: Self| { TextBlock { text: label } }),
}

#[elwindui::component]
impl CapabilityTemplated {}

const _: () = assert!(!has_template_property!(CapabilityLayout, KEY_CACHE));
const _: () = assert!(!has_template_property!(CapabilityLayout, KEY_COUNT));

const _: () = assert!(has_template_property!(CapabilityControl, KEY_TITLE));
const _: () = assert!(has_writable_template_property!(
    CapabilityControl,
    KEY_TITLE
));
const _: () = assert!(has_template_property!(CapabilityControl, KEY_CLICKS));
const _: () = assert!(!has_writable_template_property!(
    CapabilityControl,
    KEY_CLICKS
));

const _: () = assert!(has_template_property!(CapabilityControlChild, KEY_FLAGGED));
const _: () = assert!(has_writable_template_property!(
    CapabilityControlChild,
    KEY_FLAGGED
));
const _: () = assert!(has_template_property!(CapabilityControlChild, KEY_TITLE));
const _: () = assert!(has_writable_template_property!(
    CapabilityControlChild,
    KEY_TITLE
));

const _: () = assert!(!has_template_property!(CapabilityControlLeaf, KEY_DEPTH));
const _: () = assert!(!has_template_property!(CapabilityControlLeaf, KEY_FLAGGED));

const _: () = assert!(!has_writable_template_property!(
    CapabilityControl,
    KEY_FIXED
));
const _: () = assert!(has_template_property!(CapabilityTemplated, KEY_LABEL));
const _: () = assert!(has_writable_template_property!(
    CapabilityTemplated,
    KEY_LABEL
));
