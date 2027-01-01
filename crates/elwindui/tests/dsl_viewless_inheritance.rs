//! Issue #468: a component without a `view!` inherits another one (`docs/specs/dsl_spec.md` §3).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;

#[component(inherits Control)]
struct Base {
    #[param]
    unit: i32,
    #[prop(default = 1)]
    count: i32,
    #[computed(expr = count * 10)]
    total: i32,
}

#[component]
impl Base {
    #[overridable]
    fn size(&self) -> i32 {
        self.count() * self.unit()
    }

    #[overridable]
    fn twice(&self) -> i32 {
        self.size() * 2
    }
}

#[component(inherits crate::Base)]
struct Middle {
    #[prop(default = 2)]
    extra: i32,
    #[overrides]
    #[computed(expr = count * 100 + extra)]
    total: i32,
}

#[component]
impl Middle {
    #[overrides]
    fn size(&self) -> i32 {
        base::size() + self.extra()
    }
}

#[component(inherits crate::Middle)]
struct Last {}

#[component]
impl Last {
    #[overrides]
    fn size(&self) -> i32 {
        base::size() + 1000
    }
}

#[test]
fn methods_are_overridden_and_reach_the_base() {
    let middle = Middle::new(3);
    assert_eq!((middle.size(), middle.twice()), (5, 10));
    middle.set_count(4);
    middle.set_extra(1);
    assert_eq!((middle.size(), middle.twice()), (13, 26));

    let last = Last::new(3);
    assert_eq!((last.size(), last.twice()), (1005, 2010));
}

#[test]
fn a_computed_field_follows_the_inputs_of_its_new_expression() {
    assert_eq!(Base::new(1).total(), 10);
    let last = Last::new(1);
    assert_eq!(last.total(), 102);
    last.set_extra(5);
    assert_eq!(last.total(), 105);
    last.set_count(2);
    assert_eq!(last.total(), 205);
}

/// The same chain with a view, where every class holds its base.
#[component(inherits VerticalLayout)]
struct ShownBase {
    body: view! { TextBlock { text: "" } },
}

#[component]
impl ShownBase {
    #[overridable]
    fn size(&self) -> i32 {
        1
    }

    #[overridable]
    fn twice(&self) -> i32 {
        self.size() * 2
    }
}

#[component(inherits crate::ShownBase)]
struct ShownMiddle {
    body: view! {},
}

#[component]
impl ShownMiddle {
    #[overrides]
    fn size(&self) -> i32 {
        base::size() + 10
    }
}

#[component(inherits crate::ShownMiddle)]
struct ShownLast {
    body: view! {},
}

#[component]
impl ShownLast {
    #[overrides]
    fn size(&self) -> i32 {
        base::size() + 100
    }
}

#[test]
fn an_override_is_overridden_again_with_a_view() {
    assert_eq!(ShownMiddle::new().size(), 11);
    assert_eq!(ShownLast::new().size(), 111);
}
