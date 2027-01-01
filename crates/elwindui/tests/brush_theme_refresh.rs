//! Issue #462 (from #461): a semantic brush follows the theme wherever its element is written: in
//! an `if`/`match` branch, a `for` row, a template, or an `EnvironmentScope`. A theme change sets
//! only brushes again.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::graphics::{Brush, Color};
use elwindui::core::theme::{BrushStyle, PrimaryBrushEnvironment, SecondaryBrushEnvironment};
use elwindui::core::ui::{
    ControlExt as _, ControlTemplate, ControlTemplateContext, LayoutExt as _, UIElementExt,
};
use elwindui::ui::{RectangleExt as _, VerticalLayout};
use std::rc::Rc;

fn gray(level: u8) -> BrushStyle {
    BrushStyle::Value(Brush::Solid(Color::rgb(level, level, level)))
}

/// The gray level of each child's background, 0 without one.
fn levels(children: &[Rc<dyn UIElementExt>]) -> Vec<u8> {
    children
        .iter()
        .map(|child| match layout(child).background() {
            Some(Brush::Solid(color)) => color.r,
            _ => 0,
        })
        .collect()
}

fn layout(element: &Rc<dyn UIElementExt>) -> &VerticalLayout {
    element
        .as_any()
        .downcast_ref::<VerticalLayout>()
        .expect("every element is a VerticalLayout")
}

fn environment(level: u8) -> EnvironmentContext {
    let environment = EnvironmentContext::root();
    environment.set::<PrimaryBrushEnvironment>(gray(level));
    environment
}

#[component(inherits VerticalLayout)]
struct View {
    #[prop(default = true)]
    on: bool,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    #[prop(default = 1.0)]
    extent: f32,
    #[prop(default = BrushStyle::Primary)]
    tint: BrushStyle,
    body: view! {
        VerticalLayout { background: BrushStyle::Primary }
        VerticalLayout { background: tint }
        if on {
            VerticalLayout { background: BrushStyle::Primary, width: extent }
            VerticalLayout { background: tint }
            VerticalLayout { background: once!(BrushStyle::Primary) }
        } else {
            VerticalLayout {}
        }
        match on {
            true => { VerticalLayout { background: BrushStyle::Primary } }
            false => { VerticalLayout {} }
        }
        for item in items {
            VerticalLayout { background: BrushStyle::Primary, width: extent }
            VerticalLayout { background: tint }
        }
    },
}

#[component]
impl View {}

#[component(inherits Control)]
struct Templated {
    #[prop(default = true)]
    on: bool,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    #[prop(default = 1.0)]
    extent: f32,
    #[prop(default = BrushStyle::Primary)]
    tint: BrushStyle,
    template: template_view!(|control: Self| {
        VerticalLayout {
            VerticalLayout { background: BrushStyle::Primary, width: control.extent }
            VerticalLayout { background: control.tint }
            if control.on {
                VerticalLayout { background: BrushStyle::Primary }
                VerticalLayout { background: control.tint }
            } else {
                VerticalLayout {}
            }
            for item in control.items {
                VerticalLayout { background: BrushStyle::Primary, width: control.extent }
                VerticalLayout { background: control.tint }
            }
        }
    }),
}

#[component]
impl Templated {}

fn template_children(control: &Templated) -> Vec<Rc<dyn UIElementExt>> {
    let root = control.__template_root().expect("the template is applied");
    layout(&root).children().to_vec()
}

#[test]
fn a_branch_and_a_row_follow_the_theme() {
    let environment = environment(7);
    let view = View::__new_unmounted();
    ViewExt::mount(&*view, environment.clone());
    assert_eq!(levels(&view.children().to_vec()), [7; 8]);

    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(&view.children().to_vec()), [8; 8]);

    view.set_extent(2.0);
    assert_eq!(levels(&view.children().to_vec()), [8; 8]);

    view.set_tint(gray(3));
    let mixed = [8, 3, 8, 3, 8, 8, 8, 3];
    assert_eq!(levels(&view.children().to_vec()), mixed);
    environment.set::<PrimaryBrushEnvironment>(gray(9));
    assert_eq!(levels(&view.children().to_vec()), [9, 3, 9, 3, 9, 9, 9, 3]);
}

#[test]
fn a_template_follows_the_theme_without_a_property_change() {
    let environment = environment(7);
    let control = Templated::__new_unmounted();
    TemplatedExt::mount(&*control, environment.clone());
    control.apply_template();
    assert_eq!(levels(&template_children(&control)), [7; 6]);

    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(&template_children(&control)), [8; 6]);

    control.set_items(vec![1, 2]);
    environment.set::<PrimaryBrushEnvironment>(gray(9));
    assert_eq!(levels(&template_children(&control)), [9; 8]);
}

#[test]
fn a_theme_change_sets_only_brushes() {
    let environment = environment(7);
    let view = View::__new_unmounted();
    ViewExt::mount(&*view, environment.clone());
    let control = Templated::__new_unmounted();
    TemplatedExt::mount(&*control, environment.clone());
    control.apply_template();

    let branch = view.children().to_vec()[2].clone();
    let row = view.children().to_vec()[6].clone();
    let templated = template_children(&control);
    for element in [&branch, &row, &templated[0], &templated[4]] {
        layout(element).set_width(50.0);
    }
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    for element in [&branch, &row, &templated[0], &templated[4]] {
        assert_eq!(layout(element).width(), Some(50.0));
    }
}

#[component(inherits VerticalLayout)]
struct Scoped {
    #[prop(default = true)]
    on: bool,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    #[prop(default = gray(20))]
    local: BrushStyle,
    body: view! {
        EnvironmentScope { primary: local
            VerticalLayout { background: BrushStyle::Primary }
            if on {
                VerticalLayout { background: BrushStyle::Primary }
            } else {
                VerticalLayout {}
            }
            for item in items {
                VerticalLayout { background: BrushStyle::Primary }
            }
        }
        if on {
            EnvironmentScope { primary: local
                VerticalLayout { background: BrushStyle::Primary }
            }
            EnvironmentScope { secondary: local
                VerticalLayout { background: BrushStyle::Primary }
            }
        } else {
            VerticalLayout {}
        }
    },
}

#[component]
impl Scoped {}

#[component(inherits Control)]
struct ScopedTemplate {
    #[prop(default = true)]
    on: bool,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    #[prop(default = gray(20))]
    local: BrushStyle,
    template: template_view!(|control: Self| {
        VerticalLayout {
            EnvironmentScope { primary: control.local
                VerticalLayout { background: BrushStyle::Primary }
                if control.on {
                    VerticalLayout { background: BrushStyle::Primary }
                } else {
                    VerticalLayout {}
                }
                for item in control.items {
                    VerticalLayout { background: BrushStyle::Primary }
                }
            }
            if control.on {
                EnvironmentScope { primary: control.local
                    VerticalLayout { background: BrushStyle::Primary }
                }
                EnvironmentScope { secondary: control.local
                    VerticalLayout { background: BrushStyle::Primary }
                }
            } else {
                VerticalLayout {}
            }
        }
    }),
}

#[component]
impl ScopedTemplate {}

#[test]
fn elements_in_a_scope_follow_its_own_environment() {
    let environment = environment(7);
    let view = Scoped::__new_unmounted();
    ScopedExt::mount(&*view, environment.clone());
    assert_eq!(levels(&view.children().to_vec()), [20, 20, 20, 20, 7]);
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(&view.children().to_vec()), [20, 20, 20, 20, 8]);
    view.set_local(gray(21));
    assert_eq!(levels(&view.children().to_vec()), [21, 21, 21, 21, 8]);
    // A branch entered again has a scope of its own.
    view.set_on(false);
    view.set_on(true);
    view.set_local(gray(22));
    environment.set::<PrimaryBrushEnvironment>(gray(9));
    assert_eq!(levels(&view.children().to_vec()), [22, 22, 22, 22, 9]);

    let control = ScopedTemplate::__new_unmounted();
    ScopedTemplateExt::mount(&*control, environment.clone());
    control.apply_template();
    let children = || {
        let root = control.__template_root().expect("the template is applied");
        levels(&layout(&root).children().to_vec())
    };
    assert_eq!(children(), [20, 20, 20, 20, 9]);
    environment.set::<PrimaryBrushEnvironment>(gray(10));
    assert_eq!(children(), [20, 20, 20, 20, 10]);
    control.set_local(gray(21));
    assert_eq!(children(), [21, 21, 21, 21, 10]);
    control.set_on(false);
    control.set_on(true);
    control.set_local(gray(22));
    environment.set::<PrimaryBrushEnvironment>(gray(11));
    assert_eq!(children(), [22, 22, 22, 22, 11]);
}

#[component(inherits VerticalLayout)]
struct OnceTint {
    #[prop(default = true)]
    on: bool,
    #[prop(default = gray(20))]
    tint: BrushStyle,
    body: view! {
        if on { VerticalLayout { background: once!(tint) } } else { VerticalLayout {} }
    },
}

#[component]
impl OnceTint {}

#[test]
fn once_keeps_the_first_value_of_a_property() {
    let environment = environment(7);
    let view = OnceTint::__new_unmounted();
    OnceTintExt::mount(&*view, environment.clone());
    view.set_tint(gray(30));
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(&view.children().to_vec()), [20]);
}

#[test]
fn a_removed_row_and_a_dropped_control_are_released_and_stop_following() {
    let environment = environment(7);
    let view = View::__new_unmounted();
    ViewExt::mount(&*view, environment.clone());
    let row = view.children().to_vec()[6].clone();
    view.set_items(Vec::new());
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(std::slice::from_ref(&row)), [7]);
    let row = {
        let weak = Rc::downgrade(&row);
        drop(row);
        weak
    };
    assert!(row.upgrade().is_none());

    let control = Templated::__new_unmounted();
    TemplatedExt::mount(&*control, environment.clone());
    control.apply_template();
    let (element, owner) = (
        Rc::downgrade(&template_children(&control)[2]),
        Rc::downgrade(&control),
    );
    drop(control);
    environment.set::<PrimaryBrushEnvironment>(gray(9));
    assert!(owner.upgrade().is_none());
    assert!(element.upgrade().is_none());

    let owner = Rc::downgrade(&view);
    drop(view);
    assert!(owner.upgrade().is_none());
}

/// Generated components inherit the property from a builtin, here or in another crate.
#[component(inherits VerticalLayout)]
struct Part {
    body: view! { VerticalLayout {} },
}

#[component]
impl Part {}

#[component(inherits VerticalLayout)]
struct Parts {
    #[prop(default = true)]
    on: bool,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    body: view! {
        if on {
            Part { background: BrushStyle::Primary }
            elwindui_external_component_fixture::ExternalInheritBase { background: BrushStyle::Primary }
        } else {
            Part {}
        }
        for item in items {
            Part { background: BrushStyle::Primary }
            elwindui_external_component_fixture::ExternalInheritBase { background: BrushStyle::Primary }
        }
    },
}

#[component]
impl Parts {}

fn level(element: &Rc<dyn UIElementExt>) -> u8 {
    use elwindui_external_component_fixture::ExternalInheritBase;
    let any = element.as_any();
    let background = any
        .downcast_ref::<Part>()
        .map(|part| part.background())
        .or_else(|| {
            any.downcast_ref::<ExternalInheritBase>()
                .map(|part| part.background())
        })
        .expect("every element is a generated component");
    match background {
        Some(Brush::Solid(color)) => color.r,
        _ => 0,
    }
}

#[test]
fn generated_components_follow_the_theme_too() {
    let environment = environment(7);
    let view = Parts::__new_unmounted();
    PartsExt::mount(&*view, environment.clone());
    let levels = || -> Vec<u8> { view.children().to_vec().iter().map(level).collect() };
    assert_eq!(levels(), [7; 4]);
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(), [8; 4]);
}

/// A template that reads nothing of its control has no refresh, only the theme.
#[test]
fn a_standalone_template_follows_the_theme() {
    let environment = environment(7);
    let template: ControlTemplate<Templated> = elwindui::template_view!(|control: Templated| {
        VerticalLayout { VerticalLayout { background: BrushStyle::Primary } }
    });
    let control = Templated::new();
    let root = template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: environment.clone(),
    });
    let children = || levels(&layout(&root).children().to_vec());
    assert_eq!(children(), [7]);
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(children(), [8]);
}

/// The only brush is in a branch.
#[component(inherits VerticalLayout)]
struct OnlyBranch {
    #[prop(default = true)]
    on: bool,
    body: view! {
        if on { VerticalLayout { background: BrushStyle::Primary } } else { VerticalLayout {} }
    },
}

#[component]
impl OnlyBranch {}

/// A row's children, its own branch, its own rows and its own scope.
#[component(inherits VerticalLayout)]
struct Nested {
    #[prop(default = vec![1, 2])]
    items: Vec<i32>,
    #[prop(default = vec![1])]
    inner: Vec<i32>,
    body: view! {
        for item in items {
            VerticalLayout { background: BrushStyle::Primary
                VerticalLayout { background: BrushStyle::Primary }
                for other in inner {
                    VerticalLayout { background: BrushStyle::Primary }
                }
                EnvironmentScope {
                    secondary: BrushStyle::Primary,
                    VerticalLayout { background: BrushStyle::Primary }
                }
            }
        }
    },
}

#[component]
impl Nested {}

#[component(inherits VerticalLayout)]
struct LetElement {
    #[prop(default = true)]
    on: bool,
    body: view! {
        let part = VerticalLayout { background: BrushStyle::Primary };
        if on { part } else { VerticalLayout {} }
    },
}

#[component]
impl LetElement {}

#[test]
fn nested_places_follow_the_theme() {
    let environment = environment(7);
    let branch = OnlyBranch::__new_unmounted();
    OnlyBranchExt::mount(&*branch, environment.clone());
    let nested = Nested::__new_unmounted();
    NestedExt::mount(&*nested, environment.clone());
    let part = LetElement::__new_unmounted();
    LetElementExt::mount(&*part, environment.clone());
    let nested_levels = || -> Vec<Vec<u8>> {
        let rows = nested.children().to_vec();
        std::iter::once(levels(&rows))
            .chain(
                rows.iter()
                    .map(|row| levels(&layout(row).children().to_vec())),
            )
            .collect()
    };
    for level in [7, 8] {
        environment.set::<PrimaryBrushEnvironment>(gray(level));
        assert_eq!(levels(&branch.children().to_vec()), [level]);
        assert_eq!(
            nested_levels(),
            [vec![level; 2], vec![level; 3], vec![level; 3]]
        );
        assert_eq!(levels(&part.children().to_vec()), [level]);
    }
}

#[elwindui::viewmodel]
mod palettes {
    use elwindui::core::theme::BrushStyle;

    struct Palette {
        #[observable(default = BrushStyle::Primary)]
        tint: BrushStyle,
    }
}

/// A role read through a view model.
#[component(inherits VerticalLayout)]
struct FromModel {
    #[bindable]
    palette: Rc<Palette>,
    #[prop(default = true)]
    on: bool,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    body: view! {
        VerticalLayout { background: palette.tint }
        if on { VerticalLayout { background: palette.tint } } else { VerticalLayout {} }
        for item in items {
            VerticalLayout { background: palette.tint }
        }
    },
}

#[component]
impl FromModel {}

#[test]
fn a_role_from_a_view_model_follows_the_theme() {
    let environment = environment(7);
    let palette = Palette::new();
    let view = FromModel::__new_unmounted(palette.clone());
    FromModelExt::mount(&*view, environment.clone());
    let levels = || levels(&view.children().to_vec());
    assert_eq!(levels(), [7; 3]);
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(), [8; 3]);
    palette.set_tint(gray(3));
    environment.set::<PrimaryBrushEnvironment>(gray(9));
    assert_eq!(levels(), [3; 3]);
}

/// A standalone template may read values of the function that builds it, as often as it is built.
#[test]
fn a_standalone_template_keeps_clones_of_what_it_captures() {
    let environment = environment(7);
    let label = String::from("captured");
    let tint = BrushStyle::Primary;
    let text: ControlTemplate<Templated> = {
        let label = label.clone();
        elwindui::template_view!(|control: Templated| {
            TextBlock {
                text: label,
                foreground: BrushStyle::Primary,
            }
        })
    };
    let brushes: ControlTemplate<Templated> = elwindui::template_view!(|control: Templated| {
        VerticalLayout {
            VerticalLayout { background: tint.clone() }
            VerticalLayout { background: tint.clone() }
            if control.on { VerticalLayout { background: tint.clone() } } else { VerticalLayout {} }
            for item in control.items {
                VerticalLayout { background: tint.clone() }
            }
            Part { background: tint.clone() }
        }
    });
    let control = Templated::new();
    let build = |template: &ControlTemplate<Templated>| {
        template.__build(ControlTemplateContext {
            control: control.clone(),
            environment: environment.clone(),
        })
    };
    for _ in 0..2 {
        let root = build(&text);
        let block = root
            .as_any()
            .downcast_ref::<elwindui::ui::TextBlock>()
            .expect("the root is a TextBlock");
        assert_eq!(block.text.borrow().to_string(), label);
    }
    let root = build(&brushes);
    let children = || {
        let children = layout(&root).children().to_vec();
        let (part, layouts) = children.split_last().expect("five children");
        (levels(layouts), level(part))
    };
    assert_eq!(children(), (vec![7; 4], 7));
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(children(), (vec![8; 4], 8));
    control.set_items(vec![1, 2]);
    environment.set::<PrimaryBrushEnvironment>(gray(9));
    assert_eq!(children(), (vec![9; 5], 9));
}

/// Rows inside a branch and inside another row.
#[component(inherits VerticalLayout)]
struct NestedRows {
    #[prop(default = true)]
    on: bool,
    #[prop(default = vec![1])]
    items: Vec<i32>,
    body: view! {
        if on {
            VerticalLayout {
                for item in items { VerticalLayout { background: BrushStyle::Primary } }
            }
        } else { VerticalLayout {} }
        for outer in items {
            VerticalLayout {
                for item in items { VerticalLayout { background: BrushStyle::Primary } }
            }
        }
    },
}

#[component]
impl NestedRows {}

#[test]
fn nested_rows_stop_following_after_unmount() {
    let environment = environment(7);
    let view = NestedRows::__new_unmounted();
    NestedRowsExt::mount(&*view, environment.clone());
    let nested: Vec<_> = view
        .children()
        .to_vec()
        .iter()
        .flat_map(|child| layout(child).children().to_vec())
        .collect();
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(&nested), [8; 2]);
    view.unmount();
    environment.set::<PrimaryBrushEnvironment>(gray(9));
    assert_eq!(levels(&nested), [8; 2]);
}

#[test]
fn an_unmounted_view_stops_following() {
    let environment = environment(7);
    let view = View::__new_unmounted();
    ViewExt::mount(&*view, environment.clone());
    let children = view.children().to_vec();
    view.unmount();
    environment.set::<PrimaryBrushEnvironment>(gray(8));
    assert_eq!(levels(&children), [7; 8]);
}

#[component(inherits VerticalLayout)]
struct Literals {
    #[prop(default = true)]
    on: bool,
    body: view! {
        VerticalLayout { background: "#0a0a0a" }
        elwindui::ui::Rectangle { fill: "#141414" }
        if on {
            VerticalLayout { background: "#1e1e1e" }
        }
    },
}

#[component]
impl Literals {}

/// A concrete color is set when the element is built, and nothing sets it again.
#[test]
fn a_literal_color_arrives_and_stays() {
    let environment = environment(1);
    let view = Literals::__new_unmounted();
    LiteralsExt::mount(&*view, environment.clone());
    let colors = || {
        let children = view.children().to_vec();
        let rectangle = children[1]
            .as_any()
            .downcast_ref::<elwindui::ui::Rectangle>();
        let fill = match rectangle.expect("a rectangle").fill() {
            Some(Brush::Solid(color)) => color.r,
            _ => 0,
        };
        (levels(&children[..1]), fill, levels(&children[2..]))
    };
    assert_eq!(colors(), (vec![10], 20, vec![30]));
    environment.set::<PrimaryBrushEnvironment>(gray(2));
    assert_eq!(colors(), (vec![10], 20, vec![30]));
}

#[component(inherits VerticalLayout)]
struct Tinted {
    #[prop(default = gray(7))]
    tint: BrushStyle,
    body: view! { background: tint VerticalLayout {} },
}

#[component]
impl Tinted {}

#[component(inherits VerticalLayout)]
struct Outer {
    body: view! {
        Tinted { background: "#0a0a0a" }
        Tinted { background: BrushStyle::Primary }
        Tinted {}
    },
}

#[component]
impl Outer {}

/// An inner change replaces the outer brush until the theme changes.
#[test]
fn a_theme_change_sets_the_outer_brush_again() {
    let environment = environment(1);
    let view = Outer::__new_unmounted();
    OuterExt::mount(&*view, environment.clone());
    let children = view.children().to_vec();
    let tinted = |index: usize| children[index].as_any().downcast_ref::<Tinted>().unwrap();
    let levels = || {
        [0, 1, 2].map(|index| match tinted(index).background() {
            Some(Brush::Solid(color)) => color.r,
            _ => 0,
        })
    };
    assert_eq!(levels(), [10, 1, 7]);
    for index in 0..3 {
        tinted(index).set_tint(gray(50));
    }
    assert_eq!(levels(), [50, 50, 50]);
    environment.set::<PrimaryBrushEnvironment>(gray(2));
    assert_eq!(levels(), [10, 2, 50]);
}

#[component(inherits VerticalLayout)]
struct RoleBase {
    #[prop(default = BrushStyle::Primary)]
    tint: BrushStyle,
    body: view! { background: tint },
}

#[component]
impl RoleBase {}

#[component(inherits crate::RoleBase)]
struct RoleOverRole {
    body: view! { tint: BrushStyle::Primary background: BrushStyle::Secondary },
}

#[component]
impl RoleOverRole {}

#[component(inherits crate::RoleBase)]
struct RoleOverRoleReversed {
    body: view! { background: BrushStyle::Secondary tint: BrushStyle::Primary },
}

#[component]
impl RoleOverRoleReversed {}

#[component(inherits crate::RoleBase)]
struct LiteralOverRole {
    body: view! { tint: BrushStyle::Primary background: "#0a0a0a" },
}

#[component]
impl LiteralOverRole {}

#[test]
fn a_role_given_to_the_base_does_not_replace_the_brush_written_beside_it() {
    let environment = environment(1);
    environment.set::<SecondaryBrushEnvironment>(gray(2));
    let first = RoleOverRole::__new_unmounted();
    let reversed = RoleOverRoleReversed::__new_unmounted();
    let literal = LiteralOverRole::__new_unmounted();
    first.__mount(environment.clone());
    reversed.__mount(environment.clone());
    literal.__mount(environment.clone());
    let elements: [Rc<dyn UIElementExt>; 3] = [first, reversed, literal];
    let shown = || {
        elements.each_ref().map(|element| {
            let background = element
                .as_any()
                .downcast_ref::<RoleOverRole>()
                .map(|view| view.background())
                .or_else(|| {
                    element
                        .as_any()
                        .downcast_ref::<RoleOverRoleReversed>()
                        .map(|view| view.background())
                })
                .or_else(|| {
                    element
                        .as_any()
                        .downcast_ref::<LiteralOverRole>()
                        .map(|view| view.background())
                })
                .expect("one of the three views");
            match background {
                Some(Brush::Solid(color)) => color.r,
                _ => 0,
            }
        })
    };
    assert_eq!(shown(), [2, 2, 10]);
    environment.set::<PrimaryBrushEnvironment>(gray(5));
    assert_eq!(shown(), [2, 2, 10]);
    environment.set::<SecondaryBrushEnvironment>(gray(6));
    assert_eq!(shown(), [6, 6, 10]);
}

type Hook = Rc<dyn Fn()>;

thread_local! {
    static ON_ENTER: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

#[component(inherits VerticalLayout)]
struct Entering {
    body: view! {
        on_mount {
            let hook = ON_ENTER.with_borrow(Clone::clone);
            if let Some(hook) = hook { hook(); }
        }
    },
}

#[component]
impl Entering {}

#[component(inherits VerticalLayout)]
struct EnteringRows {
    #[prop(default = Vec::new())]
    items: Vec<i32>,
    body: view! {
        for item in items {
            VerticalLayout { background: BrushStyle::Primary, width: *item as f32 }
            Entering {}
            VerticalLayout { background: BrushStyle::Primary }
        }
    },
}

#[component]
impl EnteringRows {}

/// An element of a row may change the theme while the row is built (Issue #468).
#[test]
fn a_row_shows_the_theme_its_own_element_sets() {
    let environment = environment(10);
    let view = EnteringRows::__new_unmounted();
    EnteringRowsExt::mount(&*view, environment.clone());
    let row = || {
        let children = view.children().to_vec();
        levels(&[children[0].clone(), children[2].clone()])
    };
    let theme = environment.clone();
    ON_ENTER.set(Some(Rc::new(move || {
        theme.set::<PrimaryBrushEnvironment>(gray(20))
    })));
    view.set_items(vec![1]);
    ON_ENTER.set(None);
    assert_eq!(row(), [20, 20]);
    environment.set::<PrimaryBrushEnvironment>(gray(30));
    assert_eq!(row(), [30, 30]);
}

#[elwindui::viewmodel]
mod models {
    use elwindui::core::theme::BrushStyle;
    pub struct TintItem {
        #[observable(default = BrushStyle::Primary)]
        tint: BrushStyle,
    }
}

#[component(inherits VerticalLayout)]
struct ScopedRows {
    #[prop(default = Vec::new())]
    items: Vec<Rc<TintItem>>,
    body: view! {
        for item in items {
            EnvironmentScope {
                primary: item.tint
                VerticalLayout { background: BrushStyle::Primary }
                Entering {}
            }
        }
    },
}

#[component]
impl ScopedRows {}

/// The brush a row's own scope sets may change while the row is built (Issue #468).
#[test]
fn a_row_shows_the_brush_its_own_scope_gets_while_it_is_built() {
    let view = ScopedRows::new();
    let item = TintItem::new();
    item.set_tint(gray(10));
    let target = item.clone();
    ON_ENTER.set(Some(Rc::new(move || target.set_tint(gray(20)))));
    view.set_items(vec![item.clone()]);
    ON_ENTER.set(None);
    let shown = || levels(&[view.children().to_vec()[0].clone()]);
    assert_eq!(shown(), [20]);
    item.set_tint(gray(30));
    assert_eq!(shown(), [30]);
}
