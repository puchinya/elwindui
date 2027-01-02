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

use crate::widgets::{LeafPanelExt, NamedPanelExt, PanelBaseExt};
use elwindui_external_component_fixture::{ExternalInheritMiddle, ExternalInheritMiddleExt};

/// The third level of a chain whose two lower levels are in another crate.
#[elwindui::component(inherits elwindui_external_component_fixture::ExternalInheritMiddle)]
struct ThirdLevel {
    #[prop(default = 10)]
    own: i32,
}

#[elwindui::component]
impl ThirdLevel {}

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
