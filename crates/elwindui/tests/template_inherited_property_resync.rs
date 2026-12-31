//! Issue #458: inside a ControlTemplate, an attribute that reads a property of the templated
//! control follows it, whichever class declares the attribute (the element's own component, an
//! ancestor, another crate, a builtin). `once!` and a fixed `#[param]` keep the first value.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::environment::EnvironmentContext;
use elwindui::core::graphics::{Brush, Color};
use elwindui::core::layout::Visibility;
use elwindui::core::theme::{BrushStyle, PrimaryBrushEnvironment};
use elwindui::core::ui::{
    ControlExt, ControlTemplate, ControlTemplateContext, LayoutExt as _, UIElementExt,
};
use elwindui::ui::VerticalLayout;
use elwindui::{component, template_view};
use elwindui_external_component_fixture::{
    ExternalDefaultsBaseExt as _, ExternalInheritBase, ExternalProbeTabs,
    ExternalProbeTabsExt as _, ExternalShapeProbe, ExternalShapeProbeExt as _,
    RequiredExternalCard, RequiredExternalCardExt as _,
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

/// The control's own inherited, computed and environment properties as sources.
#[component(inherits Control)]
struct SourceBase {
    #[prop(default = 10.0)]
    base_extent: f32,
    template: template_view!(|parent: Self| { TextBlock { text: "base" } }),
}

#[component]
impl SourceBase {}

#[component(inherits crate::SourceBase)]
struct SourceHost {
    #[prop(default = 1.0)]
    half: f32,
    #[computed(expr = half * 2.0)]
    double: f32,
    #[environment(scoped_extent)]
    scoped: f32,
    template: template_view!(|parent: Self| {
        let side = Part { width: parent.double, height: once!(parent.double) };

        VerticalLayout {
            Part { width: parent.base_extent, height: parent.scoped }
            side
        }
    }),
}

#[component]
impl SourceHost {}

/// A Control's own settings, applied beside its template.
#[component(inherits ContentControl)]
struct SettingsHost {
    #[prop(default = brush(1))]
    tint: BrushStyle,
    #[prop(default = 10.0)]
    extent: f32,
    body: view! {
        width: once!(extent)
        foreground: once!(tint)
    },
    template: template_view!(|parent: Self| { TextBlock { text: "settings" } }),
}

#[component]
impl SettingsHost {}

/// An ordinary view: `once!` and values for another crate's `Option` Props.
#[component(inherits VerticalLayout)]
struct OrdinaryView {
    #[prop(default = 10.0)]
    extent: f32,
    #[prop(default = String::from("a"))]
    label: String,
    #[prop(default = brush(1))]
    tint: BrushStyle,
    body: view! {
        #[id("part")]
        let part = Part {
            width: once!(extent),
            height: extent,
            background: once!(tint),
            own: once!(format!("{}", extent)),
        };
        #[id("role")]
        let role = VerticalLayout { background: once!(BrushStyle::Primary) };
        #[id("probe")]
        let probe = elwindui_external_component_fixture::ExternalShapeProbe { optional: label };

        width: once!(extent)
        part
        role
        probe
        EnvironmentScope { scoped_extent: once!(extent), ScopedPart {} }
    },
}

#[component]
impl OrdinaryView {}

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
    #[prop(default = String::from("a"))]
    label: String,
    #[prop(default = Some(String::from("m")))]
    maybe: Option<String>,
    #[prop(default = 3)]
    index: usize,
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
    host.set_label("b".to_string());
    host.set_maybe(Some("n".to_string()));
    host.set_index(4);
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

#[test]
fn a_later_value_is_converted_like_the_first_one() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            VerticalLayout {
                elwindui_external_component_fixture::ExternalShapeProbe { optional: p.label }
                elwindui_external_component_fixture::RequiredExternalCard {
                    title: "t",
                    count: 1,
                    optional: None,
                    mutable_label: p.label.as_str(),
                }
                for extent in p.extents {
                    elwindui_external_component_fixture::ExternalShapeProbe {
                        optional: format!("{}{}", extent, p.label),
                    }
                    elwindui_external_component_fixture::ExternalShapeProbe { optional: p.label }
                }
            }
        }),
        &host,
    );
    change(&host);
    let children = children(&root);
    let optional = |index: usize| cast::<ExternalShapeProbe>(&children[index]).optional();
    assert_eq!(optional(0), Some("b".to_string()));
    assert_eq!(
        cast::<RequiredExternalCard>(&children[1]).mutable_label(),
        "b"
    );
    assert_eq!(optional(2), Some("1b".to_string()));
    assert_eq!(optional(3), Some("b".to_string()));
}

#[test]
fn a_fixed_param_keeps_its_first_value_in_rows_and_bindings() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            VerticalLayout {
                for extent in p.extents {
                    ExternalDerived {
                        title: format!("{}{}", extent, p.label),
                        note: format!("{}{}", extent, p.label),
                    }
                }
                if let Some(m) = p.maybe {
                    ExternalDerived { title: m, note: m }
                } else {
                    TextBlock { text: "none" }
                }
                if let Some(m) = p.maybe {
                    elwindui_external_component_fixture::RequiredExternalCard {
                        title: m,
                        count: 1,
                        optional: None,
                        mutable_label: m,
                    }
                } else {
                    TextBlock { text: "none" }
                }
            }
        }),
        &host,
    );
    host.set_label("b".to_string());
    let children = children(&root);
    let row = &cast::<ExternalDerived>(&children[0]).base;
    assert_eq!(
        (row.title(), row.note()),
        ("1a".to_string(), "1b".to_string())
    );
    assert_eq!(cast::<ExternalDerived>(&children[2]).base.note(), "m");
    assert_eq!(
        cast::<RequiredExternalCard>(&children[3]).mutable_label(),
        "m"
    );
}

#[test]
fn match_branches_follow_and_once_holds_in_branches_and_rows() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            VerticalLayout {
                match p.shown {
                    Visibility::Visible => { Part { width: p.extent, height: once!(p.extent) } }
                    _ => { Part { width: p.extent, height: once!(p.extent) } }
                }
                for item in p.extents {
                    Part { width: p.extent, height: once!(p.extent) }
                }
            }
        }),
        &host,
    );
    host.set_extent(20.0);
    let sizes: Vec<_> = children(&root)
        .iter()
        .map(|part| (part.width(), part.height()))
        .collect();
    assert_eq!(sizes, [(Some(20.0), Some(10.0)); 3]);
}

#[test]
fn a_two_way_binding_reaches_another_crates_property() {
    let host = elwindui::new!(Host());
    let root = build(
        template_view!(|p: Host| {
            elwindui_external_component_fixture::ExternalProbeTabs { selected_index <=> p.index }
        }),
        &host,
    );
    let tabs = cast::<ExternalProbeTabs>(&root);
    assert_eq!(tabs.selected_index(), 3);
    host.set_index(5);
    assert_eq!(tabs.selected_index(), 5);
    tabs.select_index(7);
    assert_eq!(host.index(), 7);
}

#[test]
fn inherited_computed_and_environment_sources_are_followed() {
    let host = elwindui::new!(SourceHost());
    let environment = elwindui::core::environment::application_environment();
    let root = default_root(&*host);
    host.base.set_base_extent(20.0);
    host.set_half(3.0);
    environment.set::<ScopedExtent>(5.0);
    let children = children(&root);
    assert_eq!(
        (children[0].width(), children[0].height()),
        (Some(20.0), Some(5.0))
    );
    assert_eq!(
        (children[1].width(), children[1].height()),
        (Some(6.0), Some(2.0)),
        "a `let` element follows, and its once! holds"
    );
}

#[test]
fn an_ordinary_view_applies_once_values_only_once() {
    let environment = elwindui::core::environment::application_environment();
    environment.set::<PrimaryBrushEnvironment>(brush(7));
    let view = OrdinaryView::new();
    let state = || {
        (
            (view.width(), view.part().width(), view.part().own()),
            view.part().background(),
            cast::<ScopedPart>(&view.children().to_vec()[3]).scoped(),
        )
    };
    let first = (
        (Some(10.0), Some(10.0), "10".to_string()),
        Some(solid(1)),
        10.0,
    );
    assert_eq!(state(), first);
    view.set_extent(20.0);
    view.set_tint(brush(2));
    view.set_label("b".to_string());
    // A theme change re-synchronises the whole view.
    environment.set::<PrimaryBrushEnvironment>(brush(8));
    assert_eq!(state(), first);
    assert_eq!(view.part().height(), Some(20.0));
    assert_eq!(view.probe().optional(), Some("b".to_string()));
    assert_eq!(
        view.role().background(),
        Some(solid(8)),
        "a brush role is still resolved against the current theme"
    );
}

#[test]
fn a_controls_own_settings_apply_once_values_only_once() {
    let environment = elwindui::core::environment::application_environment();
    environment.set::<PrimaryBrushEnvironment>(brush(7));
    let control = SettingsHost::new();
    let foreground = || {
        let owner = control.as_text_style_owner();
        owner.expect("a Control owns a text style").foreground()
    };
    let state = || (control.width(), foreground());
    assert_eq!(state(), (Some(10.0), Some(solid(1))));
    control.set_extent(20.0);
    control.set_tint(brush(2));
    environment.set::<PrimaryBrushEnvironment>(brush(8));
    assert_eq!(state(), (Some(10.0), Some(solid(1))));
}

const FIXED_COUNT: usize = 4;

/// An ordinary view: a value that never changes may initialise a fixed `#[param]`.
#[component(inherits VerticalLayout)]
struct ConstantParams {
    #[prop(default = String::from("a"))]
    label: String,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    body: view! {
        elwindui_external_component_fixture::RequiredExternalCard {
            title: once!(label),
            count: FIXED_COUNT,
            optional: None,
            mutable_label: label,
        }
        ExternalDerived { title: once!(label), note: label }
        for item in items {
            elwindui_external_component_fixture::RequiredExternalCard {
                title: "row",
                count: 1,
                optional: None,
                mutable_label: label,
            }
        }
    },
}

#[component]
impl ConstantParams {}

#[test]
fn a_constant_initialises_a_fixed_param_in_an_ordinary_view() {
    let view = ConstantParams::new();
    view.set_label("b".to_string());
    let children = view.children().to_vec();
    let card = cast::<RequiredExternalCard>(&children[0]);
    assert_eq!((card.title(), card.optional()), ("a".to_string(), None));
    assert_eq!(card.mutable_label(), "b");
    let derived = &cast::<ExternalDerived>(&children[1]).base;
    assert_eq!(
        (derived.title(), derived.note()),
        ("a".to_string(), "b".to_string())
    );
    let row = cast::<RequiredExternalCard>(&children[2]);
    assert_eq!(
        (row.optional(), row.mutable_label()),
        (None, "b".to_string())
    );
}

/// Every kind of component element with a constant brush role.
#[component(inherits VerticalLayout)]
struct BrushRoles {
    body: view! {
        VerticalLayout { background: BrushStyle::Primary }
        Part { background: BrushStyle::Primary }
        Part { background: once!(BrushStyle::Primary) }
        ExternalDerived { title: "t", background: BrushStyle::Primary }
        elwindui_external_component_fixture::ExternalInheritBase { background: BrushStyle::Primary }
        elwindui_external_component_fixture::ExternalInheritBase {
            background: once!(BrushStyle::Primary),
        }
    },
}

#[component]
impl BrushRoles {}

/// The same elements in a default template.
#[component(inherits Control)]
struct RoleHost {
    #[prop(default = 10.0)]
    extent: f32,
    template: template_view!(|parent: Self| {
        VerticalLayout {
            VerticalLayout { background: BrushStyle::Primary }
            Part { background: BrushStyle::Primary }
            Part { background: once!(BrushStyle::Primary) }
            ExternalDerived { title: "t", background: BrushStyle::Primary }
            elwindui_external_component_fixture::ExternalInheritBase {
                background: BrushStyle::Primary,
            }
            elwindui_external_component_fixture::ExternalInheritBase {
                background: once!(BrushStyle::Primary),
            }
            Part { width: parent.extent }
        }
    }),
}

#[component]
impl RoleHost {}

#[test]
fn constant_brush_roles_follow_the_theme_on_every_element() {
    let environment = elwindui::core::environment::application_environment();
    environment.set::<PrimaryBrushEnvironment>(brush(7));
    let view = BrushRoles::new();
    let host = RoleHost::new();
    let root = default_root(&*host);
    let backgrounds = |children: Vec<Rc<dyn UIElementExt>>| -> Vec<Option<Brush>> {
        vec![
            cast::<VerticalLayout>(&children[0]).background(),
            cast::<Part>(&children[1]).background(),
            cast::<Part>(&children[2]).background(),
            cast::<ExternalDerived>(&children[3]).background(),
            cast::<ExternalInheritBase>(&children[4]).background(),
            cast::<ExternalInheritBase>(&children[5]).background(),
        ]
    };
    let states = || {
        [
            backgrounds(view.children().to_vec()),
            backgrounds(children(&root)),
        ]
    };
    assert_eq!(states(), [vec![Some(solid(7)); 6], vec![Some(solid(7)); 6]]);
    environment.set::<PrimaryBrushEnvironment>(brush(8));
    // A template instance does not observe the theme; its next re-sync resolves the roles again.
    host.set_extent(20.0);
    assert_eq!(states(), [vec![Some(solid(8)); 6], vec![Some(solid(8)); 6]]);
}

/// The author's own defaulted `#[param]`s are as fixed as its required ones.
#[component(inherits VerticalLayout)]
struct OwnFixedParams {
    #[param(default = String::from("default"))]
    heading: String,
    #[param(default = BrushStyle::Primary)]
    role: BrushStyle,
    body: view! {
        elwindui_external_component_fixture::RequiredExternalCard {
            title: heading,
            count: 1,
            optional: None,
            mutable_label: heading,
        }
        ExternalDerived { title: heading, note: heading }
        VerticalLayout { background: once!(role) }
        Part { background: once!(role) }
        Part { background: role }
    },
}

#[component]
impl OwnFixedParams {}

#[test]
fn an_own_defaulted_param_is_a_fixed_value() {
    let environment = elwindui::core::environment::application_environment();
    environment.set::<PrimaryBrushEnvironment>(brush(7));
    let view = elwindui::new!(OwnFixedParams(heading: "given"));
    let children = view.children().to_vec();
    let card = cast::<RequiredExternalCard>(&children[0]);
    assert_eq!(card.title(), "given");
    assert_eq!(card.mutable_label(), "given");
    let derived = &cast::<ExternalDerived>(&children[1]).base;
    assert_eq!(
        (derived.title(), derived.note()),
        ("given".to_string(), "given".to_string())
    );
    let backgrounds = || {
        [
            cast::<VerticalLayout>(&children[2]).background(),
            cast::<Part>(&children[3]).background(),
            cast::<Part>(&children[4]).background(),
        ]
    };
    assert_eq!(
        backgrounds(),
        [Some(solid(7)), Some(solid(7)), Some(solid(7))]
    );
    environment.set::<PrimaryBrushEnvironment>(brush(8));
    assert_eq!(
        backgrounds(),
        [Some(solid(8)), Some(solid(8)), Some(solid(8))]
    );
}
