//! Issue #458: inside a ControlTemplate, an attribute that reads a property of the templated
//! control follows it, whichever class declares the attribute (the element's own component, an
//! ancestor, another crate, a builtin). `once!` and a fixed `#[param]` keep the first value.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::environment::EnvironmentContext;
use elwindui::core::graphics::{Brush, Color};
use elwindui::core::layout::Visibility;
use elwindui::core::theme::BrushStyle;
use elwindui::core::ui::{
    ControlExt, ControlTemplate, ControlTemplateContext, LayoutExt as _, UIElementExt,
};
use elwindui::ui::VerticalLayout;
use elwindui::{component, template_view};
use elwindui_external_component_fixture::{
    ExternalDefaultsBaseExt as _, RequiredExternalCard, RequiredExternalCardExt as _,
};
use std::rc::Rc;

/// A component that inherits its `width`/`visibility`/`background` from a builtin.
#[component(inherits Grid)]
struct Part {
    #[prop(default = String::new())]
    own: String,
    body: view! { TextBlock { text: own } },
}

#[component]
impl Part {}

/// Two generated levels above the builtin that declares the property.
#[component(inherits crate::Part)]
struct DerivedPart {
    body: view! { TextBlock { text: "derived" } },
}

#[component]
impl DerivedPart {}

/// Inherits two Props, a required Param from another crate.
#[component(inherits elwindui_external_component_fixture::ExternalDefaultsBase)]
struct ExternalDerived {
    body: view! { TextBlock { text: "external derived" } },
}

#[component]
impl ExternalDerived {}

#[elwindui::environment_key(name = scoped_extent, value = f32, default = 0.0)]
pub struct ScopedExtent;

#[component(inherits VerticalLayout)]
struct ScopedPart {
    #[environment(scoped_extent)]
    scoped: f32,
    body: view! { TextBlock { text: format!("{scoped}") } },
}

#[component]
impl ScopedPart {}

#[component(inherits Control)]
struct Host {
    #[prop(default = Visibility::Collapsed)]
    shown: Visibility,
    #[prop(default = 10.0)]
    extent: f32,
    #[prop(default = false)]
    flag: bool,
    #[prop(default = vec![1.0, 2.0])]
    extents: Vec<f32>,
    #[prop(default = brush(1))]
    tint: BrushStyle,
    template: template_view!(|parent: Self| {
        Part {
            visibility: parent.shown,
            width: parent.extent,
            own: format!("{}", parent.extent),
        }
    }),
}

#[component]
impl Host {}

/// The default template's bare field names, one of them hidden by a row's item.
#[component(inherits Control)]
struct BareHost {
    #[prop(default = Visibility::Collapsed)]
    shown: Visibility,
    #[prop(default = 10.0)]
    extent: f32,
    #[prop(default = String::from("a"))]
    label: String,
    #[prop(default = vec![1.0, 2.0])]
    extents: Vec<f32>,
    template: template_view!(|parent: Self| {
        VerticalLayout {
            Part { visibility: shown, width: extent }
            ExternalDerived { title: "t", note: format!("{}!", label) }
            for extent in extents {
                Part { width: extent, height: parent.extent }
            }
        }
    }),
}

#[component]
impl BareHost {}

fn brush(value: u8) -> BrushStyle {
    BrushStyle::Value(solid(value))
}

fn solid(value: u8) -> Brush {
    Brush::Solid(Color::rgb(value, value, value))
}

fn default_root(control: &dyn ControlExt) -> Rc<dyn UIElementExt> {
    assert!(control.apply_template(), "the default template applies");
    control
        .__template_root()
        .expect("an applied template has a root")
}

fn build(template: ControlTemplate<Host>, host: &Rc<Host>) -> Rc<dyn UIElementExt> {
    host.__prepare_template_presentation();
    let root = template.__build(ControlTemplateContext {
        control: host.clone(),
        environment: EnvironmentContext::root(),
    });
    host.__set_template_root(root.clone());
    root
}

fn children(root: &Rc<dyn UIElementExt>) -> Vec<Rc<dyn UIElementExt>> {
    root.as_any()
        .downcast_ref::<VerticalLayout>()
        .expect("the root is a VerticalLayout")
        .children()
        .to_vec()
}

fn cast<T: 'static>(element: &Rc<dyn UIElementExt>) -> &T {
    element
        .as_any()
        .downcast_ref::<T>()
        .expect("the element keeps its component type")
}

fn change(host: &Host) {
    host.set_extent(20.0);
    host.set_shown(Visibility::Visible);
    host.set_flag(true);
    host.set_tint(brush(2));
}

#[test]
fn inherited_properties_follow_the_alias_in_a_default_template() {
    let host = elwindui::new!(Host());
    let root = default_root(&*host);
    assert_eq!(
        (root.width(), root.visibility()),
        (Some(10.0), Visibility::Collapsed)
    );
    change(&host);
    assert_eq!(cast::<Part>(&root).own(), "20");
    assert_eq!(
        (root.width(), root.visibility()),
        (Some(20.0), Visibility::Visible)
    );
}

#[test]
fn inherited_properties_follow_bare_names_and_a_row_item_hides_one() {
    let host = elwindui::new!(BareHost());
    let root = default_root(&*host);
    host.set_extent(20.0);
    host.set_shown(Visibility::Visible);
    host.set_label("b".to_string());
    let children = children(&root);
    assert_eq!(
        (children[0].width(), children[0].visibility()),
        (Some(20.0), Visibility::Visible)
    );
    assert_eq!(cast::<ExternalDerived>(&children[1]).base.note(), "b!");
    let rows: Vec<_> = children[2..]
        .iter()
        .map(|row| (row.width(), row.height()))
        .collect();
    assert_eq!(
        rows,
        [(Some(1.0), Some(20.0)), (Some(2.0), Some(20.0))],
        "`extent` is the row's item, `parent.extent` the control's property"
    );
}

#[test]
fn inherited_properties_follow_in_a_standalone_template_and_expressions() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            DerivedPart {
                visibility: p.shown,
                width: f32::max(p.extent, 1.0),
                background: p.tint,
            }
        }),
        &host,
    );
    assert_eq!(cast::<DerivedPart>(&root).background(), Some(solid(1)));
    change(&host);
    assert_eq!(
        (root.width(), root.visibility()),
        (Some(20.0), Visibility::Visible)
    );
    assert_eq!(cast::<DerivedPart>(&root).background(), Some(solid(2)));
}

#[test]
fn inherited_properties_follow_in_branches() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            VerticalLayout {
                if p.flag {
                    Part { width: p.extent, height: 1.0 }
                } else {
                    Part { width: p.extent, height: 2.0 }
                }
            }
        }),
        &host,
    );
    host.set_extent(15.0);
    assert_eq!(children(&root)[0].width(), Some(15.0));
    change(&host);
    let shown = children(&root);
    assert_eq!(
        (shown[0].width(), shown[0].height()),
        (Some(20.0), Some(1.0))
    );
    host.set_extent(25.0);
    assert_eq!(children(&root)[0].width(), Some(25.0));
}

#[test]
fn another_crates_component_follows_its_own_and_inherited_properties() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            elwindui_external_component_fixture::RequiredExternalCard {
                title: format!("{}", p.extent),
                count: 1,
                optional: None,
                fixed: usize::from(p.flag),
                mutable_label: format!("{}", p.extent),
                visibility: p.shown,
            }
        }),
        &host,
    );
    change(&host);
    let card = cast::<RequiredExternalCard>(&root);
    assert_eq!(card.mutable_label(), "20");
    assert_eq!(root.visibility(), Visibility::Visible);
    assert_eq!(
        (card.title(), card.fixed()),
        ("10".to_string(), 0),
        "a fixed #[param] keeps the value the element was built with"
    );
}

#[test]
fn another_crates_component_leaves_an_ancestors_fixed_param() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            elwindui_external_component_fixture::ExternalDefaultsMiddle {
                title: format!("{}", p.extent),
                flag: p.flag,
                width: p.extent,
            }
        }),
        &host,
    );
    change(&host);
    let base = &cast::<elwindui_external_component_fixture::ExternalDefaultsMiddle>(&root).base;
    assert_eq!((base.flag(), root.width()), (true, Some(20.0)));
    assert_eq!(base.title(), "10");
}

#[test]
fn a_component_over_another_crates_base_follows_props_and_keeps_params() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            ExternalDerived {
                title: format!("{}", p.extent),
                flag: p.flag,
                note: format!("{}", p.extent),
                width: p.extent,
            }
        }),
        &host,
    );
    change(&host);
    let base = &cast::<ExternalDerived>(&root).base;
    assert_eq!(
        (base.flag(), base.note(), root.width()),
        (true, "20".to_string(), Some(20.0))
    );
    assert_eq!(base.title(), "10");
}

#[test]
fn once_keeps_the_first_value() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            VerticalLayout {
                width: once!(p.extent)
                background: once!(p.tint)
                Part { width: once!(p.extent), own: once!(format!("{}", p.extent)) }
                elwindui_external_component_fixture::RequiredExternalCard {
                    title: "t",
                    count: 1,
                    optional: None,
                    mutable_label: once!(format!("{}", p.extent)),
                }
            }
        }),
        &host,
    );
    change(&host);
    let layout = cast::<VerticalLayout>(&root);
    assert_eq!(
        (root.width(), layout.background()),
        (Some(10.0), Some(solid(1)))
    );
    let children = children(&root);
    assert_eq!(
        (children[0].width(), cast::<Part>(&children[0]).own()),
        (Some(10.0), "10".to_string())
    );
    assert_eq!(
        cast::<RequiredExternalCard>(&children[1]).mutable_label(),
        "10"
    );
}

#[test]
fn once_keeps_the_first_value_of_an_environment_scope() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            VerticalLayout {
                EnvironmentScope { scoped_extent: p.extent, ScopedPart {} }
                EnvironmentScope { scoped_extent: once!(p.extent), ScopedPart {} }
            }
        }),
        &host,
    );
    let scoped = || -> Vec<f32> {
        children(&root)
            .iter()
            .map(|part| cast::<ScopedPart>(part).scoped())
            .collect()
    };
    assert_eq!(scoped(), [10.0, 10.0]);
    change(&host);
    assert_eq!(scoped(), [20.0, 10.0]);
}
