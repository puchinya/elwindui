//! Issue #310: the template-property capability is a `#[class]` declaration inherited across real
//! crate boundaries, and the bridge it gates keeps its existing runtime behavior.
//!
//! `elwindui-template-capability-class-fixture` (crate A) declares the marker classes and an
//! unmarked class named `Control`; `elwindui-template-capability-fixture` (crate B) inherits them
//! and declares generated components. This test is crate C. Crates A and B carry the same
//! compile-time assertions under both `cargo check` and `--cfg rust_analyzer`.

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

/// Issue #310 addendum D2: a default template whose event closure writes through the parent alias.
#[elwindui::component(inherits Control)]
pub struct TappingBase {
    #[prop(default = String::from("initial"))]
    label: String,
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: templated_parent.label,
            on_tapped: |_event| {
                templated_parent.set_label("tapped".to_string());
            },
        }
    }),
}

#[elwindui::component]
impl TappingBase {}

/// Authors no template: inherits `TappingBase`'s default template, instantiated for itself.
#[elwindui::component(inherits crate::TappingBase)]
pub struct TappingDerived {
    #[prop(default = 0)]
    extra: i32,
}

#[elwindui::component]
impl TappingDerived {}

/// The single visual child of an applied template, as a `TextBlock`'s current text.
fn template_text(control: &dyn elwindui::core::ui::UIElementExt) -> String {
    let children = control.visual_children();
    assert_eq!(children.len(), 1, "the template has one root");
    let text = children[0]
        .as_any()
        .downcast_ref::<elwindui::ui::TextBlock>()
        .expect("the template root is a TextBlock")
        .text
        .borrow()
        .clone();
    text
}

/// Generated macros of this crate are reached through a module, never by their crate-root path.
mod entrance {
    pub(crate) use crate::*;
}

#[test]
fn the_capability_query_crosses_crate_boundaries() {
    assert!(has_template_capability!(
        entrance => __elwindui_template_capabilities_ThirdCrateTemplatable
    ));
    assert!(!has_template_capability!(
        elwindui_template_capability_fixture => __elwindui_template_capabilities_CrossCrateUnmarked
    ));
    assert!(!has_template_capability!(
        elwindui_template_capability_class_fixture => __elwindui_template_capabilities_Control
    ));
    assert!(has_template_capability!(
        entrance => __elwindui_template_capabilities_ThirdCrateTemplated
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

/// Issue #310 addendum D1/D2: a view-less component below a typed-template parent is a Control and
/// renders the nearest ancestor's default template against its own instance.
#[test]
fn a_view_less_derived_control_renders_its_ancestor_default_template() {
    use elwindui::core::ui::UIElementExt as _;
    let leaf = elwindui_template_capability_fixture::CapabilityControlLeaf::new();
    <elwindui_template_capability_fixture::CapabilityControlLeaf as WritableTemplateProperty<
        { template_property_key("title") },
    >>::__template_set(&leaf, "leaf".to_string());
    assert!(
        leaf.apply_template(),
        "the inherited default template applies"
    );
    assert_eq!(
        template_text(&*leaf),
        "child:leaf",
        "the nearest ancestor's (CapabilityControlChild) template, not CapabilityControl's"
    );
    <elwindui_template_capability_fixture::CapabilityControlLeaf as WritableTemplateProperty<
        { template_property_key("title") },
    >>::__template_set(&leaf, "again".to_string());
    assert_eq!(
        template_text(&*leaf),
        "child:again",
        "the inherited template resyncs"
    );
    assert!(!leaf.apply_template(), "a template applies once");
}

/// Two template-less hops in one crate still resolve to the nearest template-declaring ancestor.
#[test]
fn a_two_hop_template_less_chain_renders_the_nearest_ancestor_template() {
    use elwindui::core::ui::UIElementExt as _;
    use elwindui_template_capability_fixture::CapabilityControlGrandLeaf;
    let grand = CapabilityControlGrandLeaf::new();
    <CapabilityControlGrandLeaf as WritableTemplateProperty<{ template_property_key("title") }>>::__template_set(
        &grand,
        "grand".to_string(),
    );
    assert!(grand.apply_template());
    assert_eq!(template_text(&*grand), "child:grand");
    <CapabilityControlGrandLeaf as WritableTemplateProperty<{ template_property_key("title") }>>::__template_set(
        &grand,
        "resynced".to_string(),
    );
    assert_eq!(template_text(&*grand), "child:resynced");
}

/// A component's own default template wins over the one it would inherit, at each level.
#[test]
fn an_own_default_template_overrides_the_inherited_one() {
    use elwindui::core::ui::UIElementExt as _;
    use elwindui_template_capability_fixture::CapabilityControl;
    let control = CapabilityControl::new();
    <CapabilityControl as WritableTemplateProperty<TITLE>>::__template_set(
        &control,
        "a".to_string(),
    );
    assert!(control.apply_template());
    assert_eq!(template_text(&*control), "control:a");

    let child = CapabilityControlChild::new();
    <CapabilityControlChild as WritableTemplateProperty<TITLE>>::__template_set(
        &child,
        "b".to_string(),
    );
    assert!(child.apply_template());
    assert_eq!(template_text(&*child), "child:b");
}

/// Issue #310 addendum D6: a descendant that declares its own template over a base whose default
/// template is not inheritable compiles and renders its own template. (Without a template it is a
/// compile error: `tests/ui/template_less_over_opaque_base.rs`.)
#[elwindui::component(inherits elwindui_template_capability_fixture::OpaqueTemplateBase)]
pub struct OwnTemplateOverOpaque {
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: format!("own:{}", templated_parent.label),
        }
    }),
}

#[elwindui::component]
impl OwnTemplateOverOpaque {}

#[test]
fn an_own_template_over_a_non_inheritable_base_renders_itself() {
    use elwindui::core::ui::UIElementExt as _;
    use elwindui_template_capability_fixture::OpaqueTemplateBase;
    let base = OpaqueTemplateBase::new();
    assert!(base.apply_template());
    assert_eq!(template_text(&*base), "opaque:opaque");

    let derived = OwnTemplateOverOpaque::new();
    assert!(derived.apply_template());
    assert_eq!(template_text(&*derived), "own:opaque");
    <OwnTemplateOverOpaque as WritableTemplateProperty<LABEL>>::__template_set(
        &derived,
        "set".to_string(),
    );
    assert_eq!(template_text(&*derived), "own:set");
}

/// A generated component with neither a Control base nor a view stays a plain value-returning data
/// struct (D1 only applies below a generated Control).
#[elwindui::component]
pub struct PlainRecord {
    #[prop(default = 3)]
    count: i32,
}

#[elwindui::component]
impl PlainRecord {}

#[test]
fn a_view_less_non_control_component_stays_a_value_data_struct() {
    let record: PlainRecord = PlainRecord::new();
    let _: &PlainRecord = &record;
}

/// The #166 cross-crate composition inherits the external base's default template too, at every
/// further hop and crate.
#[test]
fn a_cross_crate_derived_control_renders_the_external_default_template() {
    use elwindui::core::ui::UIElementExt as _;
    let card = elwindui_template_capability_fixture::OrdinaryCard::new();
    <elwindui_template_capability_fixture::OrdinaryCard as WritableTemplateProperty<
        { template_property_key("title") },
    >>::__template_set(&card, "card".to_string());
    assert!(card.apply_template());
    assert_eq!(template_text(&*card), "card");

    let third = ThirdCrateOrdinary::new();
    <ThirdCrateOrdinary as WritableTemplateProperty<{ template_property_key("title") }>>::__template_set(
        &third,
        "third".to_string(),
    );
    assert!(third.apply_template());
    assert_eq!(template_text(&*third), "third");
}

/// Environment templates stay exact-type (WinUI implicit-style rule): an override for the base does
/// not reach the derived control, while an override for the derived control wins over the
/// inherited default.
#[test]
fn environment_templates_stay_exact_type_for_derived_controls() {
    use elwindui::core::environment::EnvironmentContext;
    use elwindui::core::ui::UIElementExt as _;
    use elwindui_template_capability_fixture::{CapabilityControlChild, CapabilityControlLeaf};

    let environment = EnvironmentContext::root();
    environment.set_control_template::<CapabilityControlChild>(Some(elwindui::template_view!(
        |templated_parent: CapabilityControlChild| {
            TextBlock {
                text: "base override",
            }
        }
    )));
    let leaf = CapabilityControlLeaf::__new_unmounted();
    leaf.__mount(environment.clone());
    assert!(leaf.apply_template());
    assert_eq!(
        template_text(&*leaf),
        "child:",
        "the base override does not reach the derived control, which keeps its inherited default"
    );

    environment.set_control_template::<CapabilityControlLeaf>(Some(elwindui::template_view!(
        |templated_parent: CapabilityControlLeaf| {
            TextBlock {
                text: "leaf override",
            }
        }
    )));
    let overridden = CapabilityControlLeaf::__new_unmounted();
    overridden.__mount(environment);
    assert!(overridden.apply_template());
    assert_eq!(template_text(&*overridden), "leaf override");
}

/// An inherited template's event closure writes through the derived target's delegated bridge, and
/// the change resyncs the inherited template.
#[test]
fn an_inherited_template_writes_through_the_derived_target() {
    use elwindui::core::ui::UIElementExt as _;
    let derived = TappingDerived::new();
    assert!(derived.apply_template());
    assert_eq!(template_text(&*derived), "initial");
    let root = derived.visual_children()[0].clone();
    elwindui::core::ui::dispatch_routed(
        &root,
        "on_tapped",
        &elwindui::core::input::TappedEventArgs {
            position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
            modifiers: elwindui::core::input::KeyModifiers::default(),
        },
        &elwindui::core::input::RoutedEventArgs::default(),
    );
    assert_eq!(
        <TappingDerived as TemplateProperty<{ template_property_key("label") }>>::__template_get(
            &derived
        ),
        "tapped"
    );
    assert_eq!(template_text(&*derived), "tapped");
}
