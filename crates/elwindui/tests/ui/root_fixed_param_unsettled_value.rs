//! Issue #458: a view root is constructed before the author's own defaulted `#[param]`s and
//! `#[prop]`s have their values, so neither may initialise a fixed `#[param]` of the base there,
//! `once!` included: the base would silently keep the default.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits elwindui_external_component_fixture::ExternalDefaultsBase)]
struct OnceParam {
    #[param(default = String::from("default"))]
    heading: String,
    body: view! {
        title: once!(heading)
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl OnceParam {}

#[elwindui::component(inherits elwindui_external_component_fixture::ExternalDefaultsBase)]
struct PlainParam {
    #[param(default = String::from("default"))]
    heading: String,
    body: view! {
        title: heading
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl PlainParam {}

#[elwindui::component(inherits elwindui_external_component_fixture::ExternalDefaultsBase)]
struct OnceProp {
    #[prop(default = String::from("default"))]
    heading: String,
    body: view! {
        title: once!(heading)
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl OnceProp {}

fn main() {}
