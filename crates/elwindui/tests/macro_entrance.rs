//! Issue #143: a crate that uses ElwindUI needs no crate-level `#![allow(..)]` for the macros that
//! `#[component]` generates, whatever way a component is brought into scope. This file denies every
//! warning, so a leftover of the generated module (an unused import, say) fails it too.

#![cfg(feature = "backend-appkit")]
#![deny(warnings)]

mod widgets {
    /// Not visible outside `widgets`, and still the base of components that are.
    mod base {
        #[elwindui::component(inherits VerticalLayout)]
        pub struct PanelBase {
            #[prop(default = 1)]
            level: i32,
            body: view! {
                TextBlock { text: format!("base {level}") }
            },
        }

        #[elwindui::component]
        impl PanelBase {}
    }

    mod named {
        #[elwindui::component(inherits crate::widgets::base::PanelBase)]
        pub struct NamedPanel {
            #[prop(default = 2)]
            width_steps: i32,
        }

        #[elwindui::component]
        impl NamedPanel {}
    }

    pub mod leaf {
        use crate::widgets::PanelBaseExt;

        // Two components in one module, one of them using the other before it is defined.
        #[elwindui::component(inherits VerticalLayout)]
        pub struct Outer {
            body: view! {
                crate::widgets::leaf::LeafPanel { level: 7 }
            },
        }

        #[elwindui::component]
        impl Outer {}

        #[elwindui::component(inherits crate::widgets::NamedPanel)]
        pub struct LeafPanel {
            #[prop(default = 3)]
            depth: i32,
        }

        #[elwindui::component]
        impl LeafPanel {}
    }

    // A base needs the glob form (`docs/specs/dsl_spec.md` §3); use alone does not.
    pub use base::PanelBaseExt;
    pub use leaf::{LeafPanel, LeafPanelExt, Outer};
    pub use named::*;
}

mod user {
    use crate::widgets::{LeafPanel, LeafPanelExt, NamedPanel, NamedPanelExt};

    #[elwindui::component(inherits VerticalLayout)]
    pub struct Screen {
        #[prop(default = 4)]
        level: i32,
        body: view! {
            #[id("named")]
            let named = NamedPanel { level: level  width_steps: 5  spacing: 6.0 };
            #[id("leaf")]
            let leaf = LeafPanel { level: 8  depth: 9 };

            named
            leaf
        },
    }

    #[elwindui::component]
    impl Screen {}
}

/// This crate under another name, as a macro of its own might call it.
extern crate self as me;

use crate::widgets::{LeafPanelExt, NamedPanelExt, PanelBaseExt};
use elwindui::core::ui::UIElementExt;
use elwindui_external_component_fixture::{ExternalInheritMiddle, ExternalInheritMiddleExt};

/// The third level of a chain whose two lower levels are in another crate.
#[elwindui::component(inherits elwindui_external_component_fixture::ExternalInheritMiddle)]
struct ThirdLevel {
    #[prop(default = 10)]
    own: i32,
}

#[elwindui::component]
impl ThirdLevel {}

/// Inherits a component whose base is in a module that is private to `widgets`.
#[elwindui::component(inherits crate::widgets::NamedPanel)]
struct OutsideWidgets {
    #[prop(default = 18)]
    outside: i32,
}

#[elwindui::component]
impl OutsideWidgets {}

/// The same across crates: `ExternalOverPrivateBase`'s base is private in its crate.
#[elwindui::component(inherits elwindui_external_component_fixture::ExternalOverPrivateBase)]
struct OutsideCrate {
    #[prop(default = 19)]
    outside: i32,
}

#[elwindui::component]
impl OutsideCrate {}

/// Uses this crate's component through its other name.
#[elwindui::component(inherits VerticalLayout)]
struct ByAlias {
    #[prop(default = 20)]
    own: i32,
    body: view! {
        me::widgets::LeafPanel { level: 21 }
        me::later::Later { level: 35 }
    },
}

#[elwindui::component]
impl ByAlias {}

#[elwindui::class(inherits = elwindui::core::ui::UIElement)]
pub struct BoundedBase {}

#[elwindui::class]
impl BoundedBase {
    fn construct() -> Self {
        Self {
            base: elwindui::core::ui::UIElement::construct(),
        }
    }
}

/// Two classes in one module whose `impl`s end in the same bound.
#[elwindui::class(inherits = crate::BoundedBase)]
pub struct BoundedA {}

#[elwindui::class]
impl BoundedA
where
    i32: Copy,
{
    fn construct() -> Self {
        Self {
            base: crate::BoundedBase::construct(),
        }
    }
}

#[elwindui::class(inherits = crate::BoundedBase)]
pub struct BoundedB {}

#[elwindui::class]
impl BoundedB
where
    i32: Copy,
{
    fn construct() -> Self {
        Self {
            base: crate::BoundedBase::construct(),
        }
    }
}

#[elwindui::component(inherits Control)]
struct Framed {
    #[prop(default = String::from("caption"))]
    caption: String,
    template: template_view!(|alias: Self| {
        TextBlock {
            text: alias.caption,
        }
    }),
}

#[elwindui::component]
impl Framed {}

#[test]
fn a_component_is_used_through_every_kind_of_import() {
    let screen = elwindui::new!(crate::user::Screen(level: 11));
    assert_eq!(screen.named().level(), 11);
    assert_eq!(screen.named().width_steps(), 5);
    assert_eq!(screen.leaf().level(), 8);
    assert_eq!(screen.leaf().width_steps(), 2);
    assert_eq!(screen.leaf().depth(), 9);
    let _outer = elwindui::new!(crate::widgets::Outer());
}

#[test]
fn a_chain_that_crosses_crates_keeps_its_levels() {
    let middle = elwindui::new!(elwindui_external_component_fixture::ExternalInheritMiddle(
        middle_only: 12
    ));
    assert_eq!(middle.middle_only(), 12);
    let _: std::rc::Rc<ExternalInheritMiddle> = middle;
    let third = elwindui::new!(crate::ThirdLevel(own: 13, middle_only: 14));
    assert_eq!(third.own(), 13);
    assert_eq!(third.middle_only(), 14);
}

#[test]
fn a_private_base_is_inherited_from_outside() {
    use elwindui_external_component_fixture::ExternalPrivateBaseExt;

    let panel = elwindui::new!(crate::OutsideWidgets(level: 22, outside: 23));
    assert_eq!((panel.level(), panel.outside()), (22, 23));
    let external = elwindui::new!(crate::OutsideCrate(depth: 24));
    assert_eq!((external.depth(), external.outside()), (24, 19));
}

#[test]
fn a_component_with_written_storage_is_built_from_another_crate() {
    let raw = elwindui::new!(elwindui_external_component_fixture::ExternalRawMiddle(title: "t", badge: "b"));
    assert_eq!(raw.current_badge(), "b");
}

#[test]
fn this_crate_is_reached_under_another_name() {
    let panel = elwindui::new!(me::widgets::NamedPanel(level: 25));
    assert_eq!(panel.level(), 25);
    let by_alias = elwindui::new!(crate::ByAlias(own: 26));
    assert_eq!(by_alias.own(), 26);
}

/// A component with the name of another crate's, which this module calls by an import.
mod same_name {
    use elwindui_external_component_fixture as external;
    use external::ExternalPrivateBaseExt;

    #[elwindui::component(inherits VerticalLayout)]
    pub struct ExternalOverPrivateBase {
        #[prop(default = 27)]
        own: i32,
        body: view! {
            external::ExternalOverPrivateBase { depth: 28 }
        },
    }

    #[elwindui::component]
    impl ExternalOverPrivateBase {}

    #[test]
    fn each_is_reached_by_its_path() {
        let other = elwindui::new!(external::ExternalOverPrivateBase(depth: 29));
        assert_eq!(other.depth(), 29);
        let absolute = elwindui::new!(
            ::elwindui_external_component_fixture::ExternalOverPrivateBase(depth: 33)
        );
        assert_eq!(absolute.depth(), 33);
        {
            use elwindui_external_component_fixture as local;
            let by_local = elwindui::new!(local::ExternalOverPrivateBase(depth: 34));
            assert_eq!(by_local.depth(), 34);
        }
        let own = elwindui::new!(crate::same_name::ExternalOverPrivateBase(own: 30));
        assert_eq!(own.own(), 30);
    }
}

/// A module with the name of the crate that it wraps.
mod wraps {
    #[allow(dead_code)]
    mod elwindui_external_component_fixture {
        pub use ::elwindui_external_component_fixture::*;
    }

    #[elwindui::component(inherits elwindui_external_component_fixture::ExternalInheritMiddle)]
    pub struct OverWrapped {
        #[prop(default = 31)]
        own: i32,
    }

    #[elwindui::component]
    impl OverWrapped {}

    #[test]
    fn a_base_is_found_as_its_path_says() {
        let panel = elwindui::new!(crate::wraps::OverWrapped(own: 32));
        assert_eq!(panel.own(), 32);
    }
}

/// A path from the crates' root, past a module of the same name.
mod absolute {
    #[allow(dead_code)]
    mod elwindui_external_component_fixture {}

    #[elwindui::component(inherits::elwindui_external_component_fixture::ExternalInheritMiddle)]
    pub struct OverAbsolute {
        #[prop(default = 36)]
        own: i32,
    }

    #[elwindui::component]
    impl OverAbsolute {}

    #[test]
    fn a_leading_separator_is_kept() {
        use elwindui::core::ui::UIElementExt;

        let panel = elwindui::new!(crate::absolute::OverAbsolute(width: 37.0));
        assert_eq!((panel.own(), panel.width()), (36, Some(37.0)));
    }
}

/// A component with the name of another crate's, and components that inherit the one and the other.
mod same_name_as_a_base {
    use elwindui_external_component_fixture::ExternalInheritBaseExt as _;

    #[elwindui::component(inherits VerticalLayout)]
    pub struct ExternalInheritBase {
        #[prop(default = 41)]
        level: i32,
    }

    #[elwindui::component]
    impl ExternalInheritBase {}

    #[elwindui::component(inherits crate::same_name_as_a_base::ExternalInheritBase)]
    pub struct OverThisCrate {
        #[prop(default = 42)]
        own: i32,
    }

    #[elwindui::component]
    impl OverThisCrate {}

    #[elwindui::component(inherits elwindui_external_component_fixture::ExternalInheritBase)]
    pub struct OverOtherCrate {
        #[prop(default = 43)]
        level: i32,
        body: view! {
            TextBlock { text: format!("{heading}:{level}") }
        },
    }

    #[elwindui::component]
    impl OverOtherCrate {}

    #[elwindui::class(inherits = elwindui_external_component_fixture::ExternalInheritBase)]
    pub struct ClassOverOtherCrate {}

    #[elwindui::class]
    impl ClassOverOtherCrate {
        pub fn construct() -> Self {
            Self {
                base: elwindui_external_component_fixture::ExternalInheritBase::construct(),
            }
        }
    }

    #[test]
    fn a_base_is_the_one_its_path_names() {
        let this = elwindui::new!(crate::same_name_as_a_base::OverThisCrate());
        assert_eq!((this.level(), this.own()), (41, 42));
        let other = elwindui::new!(crate::same_name_as_a_base::OverOtherCrate(heading: "h"));
        assert_eq!((other.heading(), other.level()), ("h".to_string(), 43));
        assert_eq!(ClassOverOtherCrate::new().heading(), "external-before");
    }
}

/// A class over a component of another crate, and a class over that class.
mod class_over_component {
    use elwindui::core::ui::UIElementExt;

    #[elwindui::class(inherits = elwindui_external_component_fixture::ExternalInheritMiddle)]
    pub struct OverComponent {}

    #[elwindui::class]
    impl OverComponent {
        pub fn construct() -> Self {
            Self {
                base: elwindui_external_component_fixture::ExternalInheritMiddle::construct(),
            }
        }
    }

    #[elwindui::class(inherits = crate::class_over_component::OverComponent)]
    pub struct OverClass {}

    #[elwindui::class]
    impl OverClass {
        pub fn construct() -> Self {
            Self {
                base: crate::class_over_component::OverComponent::construct(),
            }
        }
    }

    #[test]
    fn a_class_inherits_a_component() {
        let last = OverClass::new();
        last.set_width(45.0);
        assert_eq!(last.width(), Some(45.0));
    }
}

/// `#[class]` arguments that are written on the `impl` too.
mod on_the_impl {
    #[elwindui::class(inherits = crate::BoundedBase)]
    pub struct Middle {}

    #[elwindui::class(inherits = crate::BoundedBase)]
    impl Middle {
        pub fn construct() -> Self {
            Self {
                base: crate::BoundedBase::construct(),
            }
        }
    }
}

#[elwindui::class(inherits = crate::on_the_impl::Middle)]
pub struct OverMiddle {}

#[elwindui::class]
impl OverMiddle {
    fn construct() -> Self {
        Self {
            base: crate::on_the_impl::Middle::construct(),
        }
    }
}

#[test]
fn class_arguments_on_the_impl_keep_the_class_visible() {
    OverMiddle::new().set_width(1.0);
}

#[test]
fn classes_with_the_same_bound_share_a_module() {
    let (a, b) = (BoundedA::new(), BoundedB::new());
    a.set_width(1.0);
    b.set_width(2.0);
}

#[test]
fn expressions_nest_in_closures_and_arguments() {
    let level = || {
        elwindui::new!(crate::widgets::NamedPanel(
            level: elwindui::new!(crate::widgets::NamedPanel(level: 15)).level() + 1
        ))
        .level()
    };
    assert_eq!(level(), 16);
    let _template = elwindui::template_view!(|framed: crate::Framed| {
        VerticalLayout {
            crate::widgets::NamedPanel { level: 17 }
            TextBlock { text: framed.caption }
        }
    });
}

/// Used by `ByAlias` above, before its own expansion.
mod later {
    #[elwindui::component(inherits VerticalLayout)]
    pub struct Later {
        #[prop(default = 1)]
        level: i32,
        body: view! {
            TextBlock { text: format!("{level}") }
        },
    }

    #[elwindui::component]
    impl Later {}
}
