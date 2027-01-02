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

/// Generated macros of this crate are reached through a module, never by their crate-root path.
mod entrance {
    pub(crate) use crate::*;
}

const _: () = assert!(has_template_capability!(
    entrance => __elwindui_template_capabilities_CrossCrateTemplatable
));
const _: () = assert!(!has_template_capability!(
    entrance => __elwindui_template_capabilities_CrossCrateUnmarked
));
const _: () = assert!(has_template_capability!(
    elwindui_template_capability_class_fixture => __elwindui_template_capabilities_TemplatableGrandChild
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
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: format!("control:{}", title),
        }
    }),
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
            text: format!("child:{}", templated_parent.title),
        }
    }),
}

#[elwindui::component]
impl CapabilityControlChild {}

/// A view-less leaf below a typed-template intermediate: it is generated as a composed Control
/// (a synthesized `view! {}`, Issue #310 addendum D1), bridges its own and every inherited key, and
/// inherits the intermediate's default template (D2). The rust-analyzer shadow reaches the same
/// answer through the intermediate's `@if_effective_view` query (D4).
#[elwindui::component(inherits crate::CapabilityControlChild)]
pub struct CapabilityControlLeaf {
    #[prop(default = 0)]
    depth: i32,
}

#[elwindui::component]
impl CapabilityControlLeaf {}

/// A second template-less hop: it still renders the nearest template-declaring ancestor's default
/// (`CapabilityControlChild`), never the more distant `CapabilityControl` one.
#[elwindui::component(inherits crate::CapabilityControlLeaf)]
pub struct CapabilityControlGrandLeaf {
    #[prop(default = false)]
    marked: bool,
}

#[elwindui::component]
impl CapabilityControlGrandLeaf {}

/// Issue #310 addendum D6: the template's `on_update` passes the alias as the concrete
/// `Rc<OpaqueTemplateBase>`, so the default template cannot be instantiated for a derived target.
/// It keeps its concrete-only factory; a template-less descendant is a compile error
/// (`tests/ui/template_less_over_opaque_base.rs`), and a descendant with its own template is fine.
pub fn opaque_parent_strong_count(parent: &std::rc::Rc<OpaqueTemplateBase>) -> usize {
    std::rc::Rc::strong_count(parent)
}

#[elwindui::component(inherits Control)]
pub struct OpaqueTemplateBase {
    #[prop(default = String::from("opaque"))]
    label: String,
    template: template_view!(|this: Self| {
        on_update(label) {
            let _ = crate::opaque_parent_strong_count(&this);
        }
        TextBlock {
            text: format!("opaque:{}", this.label),
        }
    }),
}

#[elwindui::component]
impl OpaqueTemplateBase {}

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

const _: () = assert!(has_writable_template_property!(
    CapabilityControlLeaf,
    KEY_DEPTH
));
const _: () = assert!(has_writable_template_property!(
    CapabilityControlLeaf,
    KEY_FLAGGED
));
const _: () = assert!(has_writable_template_property!(
    CapabilityControlLeaf,
    KEY_TITLE
));
const _: () = assert!(has_template_property!(CapabilityControlLeaf, KEY_CLICKS));
const _: () = assert!(!has_writable_template_property!(
    CapabilityControlLeaf,
    KEY_CLICKS
));

const _: () = assert!(!has_writable_template_property!(
    CapabilityControl,
    KEY_FIXED
));
const _: () = assert!(has_template_property!(CapabilityTemplated, KEY_LABEL));
const _: () = assert!(has_writable_template_property!(
    CapabilityTemplated,
    KEY_LABEL
));

// ---------------------------------------------------------------------------------------------
// Ordinary composed views: the bridge produced by real `generate_view`'s capability gate (not the
// explicit-template path), and the rust-analyzer shadow's effective-view query that mirrors it.
//
// A Control-derived component cannot author `body: view!` (it must use `template_view!`), so the
// supported ordinary Control-composed view is the one a view-less component gets when it inherits
// a generated Control component from another crate (a synthesized `view! {}`, Issue #166). Further
// view-less same-crate components inherit that ordinary view (`codegen::resolve_view_for`).
// ---------------------------------------------------------------------------------------------

const KEY_CLOSABLE: u64 = template_property_key("closable");
const KEY_NOTE: u64 = template_property_key("note");
const KEY_TAPS: u64 = template_property_key("taps");
const KEY_SEED: u64 = template_property_key("seed");
const KEY_MARKED: u64 = template_property_key("marked");
const KEY_LEVEL: u64 = template_property_key("level");

/// Authors no view and inherits a Control-derived component from another crate: its effective
/// view is the synthesized ordinary composition, so its bridge comes from the capability gate.
#[elwindui::component(inherits elwindui_external_component_fixture::ExternalProbeItem)]
pub struct OrdinaryCard {
    #[prop(default = String::from("ordinary"))]
    note: String,
    #[state(default = 0)]
    taps: i32,
    #[param(default = 3)]
    seed: i32,
}

#[elwindui::component]
impl OrdinaryCard {}

/// A same-crate user-defined intermediate that authors no view: real generation inherits
/// `OrdinaryCard`'s ordinary view, retargeted; the shadow asks `OrdinaryCard`'s
/// `@if_effective_view` query for the same answer.
#[elwindui::component(inherits crate::OrdinaryCard)]
pub struct OrdinaryCardChild {
    #[prop(default = false)]
    marked: bool,
}

#[elwindui::component]
impl OrdinaryCardChild {}

/// Two view-less same-crate hops below the ordinary view.
#[elwindui::component(inherits crate::OrdinaryCardChild)]
pub struct OrdinaryCardGrandChild {
    #[prop(default = 0)]
    level: i32,
}

#[elwindui::component]
impl OrdinaryCardGrandChild {}

const _: () = assert!(has_writable_template_property!(OrdinaryCard, KEY_NOTE));
const _: () = assert!(has_template_property!(OrdinaryCard, KEY_TAPS));
const _: () = assert!(!has_writable_template_property!(OrdinaryCard, KEY_TAPS));
const _: () = assert!(!has_writable_template_property!(OrdinaryCard, KEY_SEED));
const _: () = assert!(has_writable_template_property!(OrdinaryCard, KEY_CLOSABLE));

const _: () = assert!(has_writable_template_property!(
    OrdinaryCardChild,
    KEY_MARKED
));
const _: () = assert!(has_writable_template_property!(OrdinaryCardChild, KEY_NOTE));
const _: () = assert!(has_template_property!(OrdinaryCardChild, KEY_TAPS));
const _: () = assert!(!has_writable_template_property!(
    OrdinaryCardChild,
    KEY_TAPS
));
const _: () = assert!(!has_writable_template_property!(
    OrdinaryCardChild,
    KEY_SEED
));
const _: () = assert!(has_writable_template_property!(
    OrdinaryCardChild,
    KEY_CLOSABLE
));

const _: () = assert!(has_writable_template_property!(
    OrdinaryCardGrandChild,
    KEY_LEVEL
));
const _: () = assert!(has_writable_template_property!(
    OrdinaryCardGrandChild,
    KEY_MARKED
));
const _: () = assert!(has_writable_template_property!(
    OrdinaryCardGrandChild,
    KEY_NOTE
));
const _: () = assert!(has_template_property!(OrdinaryCardGrandChild, KEY_TAPS));
const _: () = assert!(!has_writable_template_property!(
    OrdinaryCardGrandChild,
    KEY_SEED
));
const _: () = assert!(has_writable_template_property!(
    OrdinaryCardGrandChild,
    KEY_CLOSABLE
));
