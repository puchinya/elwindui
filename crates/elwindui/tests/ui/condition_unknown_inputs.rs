// `docs/specs/dsl_spec.md` §5: what a method of an own field or a function reads is unknown, so a
// condition that calls one is rejected. Anything that is not one expression is, too.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

fn ready(_: i32) -> bool {
    true
}

#[elwindui::component(inherits VerticalLayout)]
struct MethodOfAField {
    #[prop(default = String::new())]
    name: String,
    body: view! {
        if name.len() > 0 { TextBlock { text: "named" } }
    },
}

#[elwindui::component]
impl MethodOfAField {}

#[elwindui::component(inherits VerticalLayout)]
struct FunctionCall {
    #[prop(default = 1)]
    n: i32,
    body: view! {
        if ready(n) && n > 0 { TextBlock { text: "ready" } }
    },
}

#[elwindui::component]
impl FunctionCall {}

#[elwindui::component(inherits VerticalLayout)]
struct NotAnExpression {
    #[prop(default = 1)]
    n: i32,
    body: view! {
        if n > { TextBlock { text: "?" } }
    },
}

#[elwindui::component]
impl NotAnExpression {}

fn main() {}
