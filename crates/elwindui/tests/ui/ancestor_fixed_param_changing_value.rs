//! Issue #462: a use site may set a defaulted `#[param]` that another crate's ancestor declares, but
//! not to a value that changes, nor through a component in this crate that inherits it.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits elwindui_external_component_fixture::ExternalDefaultsBase)]
struct Local {
    body: view! { TextBlock { text: "local" } },
}

#[elwindui::component]
impl Local {}

#[elwindui::component(inherits VerticalLayout)]
struct User {
    #[prop(default = 1)]
    number: i32,
    body: view! { Local { title: "title", step: number } },
}

#[elwindui::component]
impl User {}

fn main() {}
