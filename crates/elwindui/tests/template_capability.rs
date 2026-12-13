//! Issue #310: the template-property capability is a `#[class]` declaration inherited across real
//! crate boundaries, and the bridge it gates keeps its existing runtime behavior.
//!
//! `elwindui-template-capability-class-fixture` (crate A) declares the marker classes and an
//! unmarked class named `Control`; `elwindui-template-capability-fixture` (crate B) inherits them
//! and declares generated components. This test is crate C. Crates A and B carry the same
//! compile-time assertions under both `cargo check` and `--cfg rust_analyzer`.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::ui::{TemplateProperty, WritableTemplateProperty};
use elwindui_template_capability_class_fixture::{
    TemplatableExt as _, has_template_capability, has_template_property,
    has_writable_template_property, template_property_key,
};
use elwindui_template_capability_fixture::{
    CapabilityControlChild, CapabilityTemplated, OrdinaryCardChild, OrdinaryCardGrandChild,
};

/// A third class hop, two crates away from the marker.
#[elwindui::class(inherits = elwindui_template_capability_fixture::CrossCrateTemplatable)]
pub struct ThirdCrateTemplatable {}

#[elwindui::class]
impl ThirdCrateTemplatable {
    fn construct() -> Self {
        Self {
            base: elwindui_template_capability_fixture::CrossCrateTemplatable::construct(),
        }
    }
}

/// A generated component two crates below the framework `Control`, through a user-defined
/// intermediate in another crate.
#[elwindui::component(inherits elwindui_template_capability_fixture::CapabilityControlChild)]
pub struct ThirdCrateTemplated {
    #[prop(default = String::from("third"))]
    caption: String,
    #[state(default = 7)]
    level: i32,
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: templated_parent.caption,
        }
    }),
}

#[elwindui::component]
impl ThirdCrateTemplated {}

const TITLE: u64 = template_property_key("title");
const FLAGGED: u64 = template_property_key("flagged");
const CAPTION: u64 = template_property_key("caption");
const LABEL: u64 = template_property_key("label");
const LEVEL: u64 = template_property_key("level");
const NOTE: u64 = template_property_key("note");
const MARKED: u64 = template_property_key("marked");
const DEPTH: u64 = template_property_key("depth");
const CLOSABLE: u64 = template_property_key("closable");

/// Authors no view and inherits a crate-B component that itself inherits an ordinary view: its
/// effective view is synthesized (Issue #166), so its bridge comes from real `generate_view`'s
/// capability gate, and every key crate B's generated chain bridges is delegated to it.
#[elwindui::component(inherits elwindui_template_capability_fixture::OrdinaryCardGrandChild)]
pub struct ThirdCrateOrdinary {
    #[prop(default = 1)]
    depth: i32,
}

#[elwindui::component]
impl ThirdCrateOrdinary {}

#[test]
fn the_capability_query_crosses_crate_boundaries() {
    assert!(has_template_capability!(
        crate::__elwindui_template_capabilities_ThirdCrateTemplatable
    ));
    assert!(!has_template_capability!(
        elwindui_template_capability_fixture::__elwindui_template_capabilities_CrossCrateUnmarked
    ));
    assert!(!has_template_capability!(
        elwindui_template_capability_class_fixture::__elwindui_template_capabilities_Control
    ));
    assert!(has_template_capability!(
        crate::__elwindui_template_capabilities_ThirdCrateTemplated
    ));
}

#[test]
fn a_cross_crate_component_bridges_its_properties() {
    assert!(has_writable_template_property!(
        ThirdCrateTemplated,
        CAPTION
    ));
    assert!(has_template_property!(ThirdCrateTemplated, LEVEL));
    assert!(!has_writable_template_property!(ThirdCrateTemplated, LEVEL));

    let third = ThirdCrateTemplated::__new_unmounted();
    assert_eq!(
        <ThirdCrateTemplated as TemplateProperty<CAPTION>>::__template_get(&*third),
        "third"
    );
}

#[test]
fn the_gated_bridge_keeps_its_runtime_behavior() {
    let child = CapabilityControlChild::__new_unmounted();
    assert_eq!(
        <CapabilityControlChild as TemplateProperty<TITLE>>::__template_get(&*child),
        ""
    );
    <CapabilityControlChild as WritableTemplateProperty<TITLE>>::__template_set(
        &*child,
        "updated".to_string(),
    );
    assert_eq!(
        <CapabilityControlChild as TemplateProperty<TITLE>>::__template_get(&*child),
        "updated"
    );
    <CapabilityControlChild as WritableTemplateProperty<FLAGGED>>::__template_set(&*child, true);
    assert!(<CapabilityControlChild as TemplateProperty<FLAGGED>>::__template_get(&*child));

    let templated = CapabilityTemplated::__new_unmounted();
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = notified.clone();
    let _subscription = <CapabilityTemplated as TemplateProperty<LABEL>>::__template_subscribe(
        &*templated,
        move || counter.set(counter.get() + 1),
    );
    <CapabilityTemplated as WritableTemplateProperty<LABEL>>::__template_set(
        &*templated,
        "label".to_string(),
    );
    assert_eq!(notified.get(), 1);
    assert_eq!(
        <CapabilityTemplated as TemplateProperty<LABEL>>::__template_get(&*templated),
        "label"
    );
}

#[test]
fn an_ordinary_view_target_bridges_its_inherited_properties() {
    assert!(has_writable_template_property!(ThirdCrateOrdinary, DEPTH));
    assert!(has_writable_template_property!(ThirdCrateOrdinary, LEVEL));
    assert!(has_writable_template_property!(ThirdCrateOrdinary, MARKED));
    assert!(has_writable_template_property!(ThirdCrateOrdinary, NOTE));
    assert!(has_writable_template_property!(
        ThirdCrateOrdinary,
        CLOSABLE
    ));
    assert!(has_writable_template_property!(ThirdCrateOrdinary, TITLE));
}

#[test]
fn a_delegated_bridge_reads_writes_and_notifies_through_the_declaring_ancestor() {
    // `note` is declared two generated hops above `OrdinaryCardGrandChild`; `marked` one hop.
    let grand_child = OrdinaryCardGrandChild::__new_unmounted();
    assert_eq!(
        <OrdinaryCardGrandChild as TemplateProperty<NOTE>>::__template_get(&*grand_child),
        "ordinary"
    );

    let note_notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = note_notified.clone();
    let _note = <OrdinaryCardGrandChild as TemplateProperty<NOTE>>::__template_subscribe(
        &*grand_child,
        move || counter.set(counter.get() + 1),
    );
    <OrdinaryCardGrandChild as WritableTemplateProperty<NOTE>>::__template_set(
        &*grand_child,
        "delegated".to_string(),
    );
    assert_eq!(note_notified.get(), 1);
    assert_eq!(
        <OrdinaryCardGrandChild as TemplateProperty<NOTE>>::__template_get(&*grand_child),
        "delegated"
    );
    // The write lands in the declaring ancestor's own storage, seen through every hop.
    assert_eq!(
        <OrdinaryCardChild as TemplateProperty<NOTE>>::__template_get(&grand_child.base),
        "delegated"
    );

    // A change to an unrelated inherited property does not notify the `note` subscription.
    <OrdinaryCardGrandChild as WritableTemplateProperty<MARKED>>::__template_set(
        &*grand_child,
        true,
    );
    assert!(<OrdinaryCardGrandChild as TemplateProperty<MARKED>>::__template_get(&*grand_child));
    assert_eq!(note_notified.get(), 1);
}
