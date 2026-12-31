//! Issue #458: a view root is constructed before the author's own defaulted `#[param]`s and
//! `#[prop]`s have their values, so neither may initialise a fixed `#[param]` of the base there,
//! `once!` included: the base would silently keep the default. Issue #462: a base in the same crate
//! follows the same rule, and neither kind of fixed `#[param]` takes a value that changes.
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

#[elwindui::component(inherits VerticalLayout)]
struct LocalBase {
    #[param]
    title: String,
    #[param(default = 1)]
    step: i32,
    body: view! { TextBlock { text: title } },
}

#[elwindui::component]
impl LocalBase {}

#[elwindui::component(inherits crate::LocalBase)]
struct LocalUnsettled {
    #[param(default = String::from("default"))]
    heading: String,
    body: view! {
        title: heading
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl LocalUnsettled {}

#[elwindui::component(inherits crate::LocalBase)]
struct LocalChanging {
    #[prop(default = 2)]
    number: i32,
    body: view! {
        title: "title"
        step: number
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl LocalChanging {}

/// The middle component already gives the base its title.
#[elwindui::component(inherits crate::LocalBase)]
struct Titled {
    body: view! {
        title: "title"
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl Titled {}

#[elwindui::component(inherits crate::Titled)]
struct Retitled {
    body: view! {
        title: "again"
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl Retitled {}

#[elwindui::component(inherits Control)]
struct TemplateBase {
    #[param]
    shell: String,
    template: template_view!(|base: Self| { TextBlock { text: base.shell } }),
}

#[elwindui::component]
impl TemplateBase {}

/// A template component's settings follow the same rule.
#[elwindui::component(inherits crate::TemplateBase)]
struct TemplateUnsettled {
    #[prop(default = String::from("default"))]
    heading: String,
    body: view! { shell: heading },
    template: template_view!(|derived: Self| { TextBlock { text: "derived" } }),
}

#[elwindui::component]
impl TemplateUnsettled {}

#[elwindui::viewmodel]
mod labels {
    pub struct Labels {
        #[observable(default = String::from("label"))]
        text: String,
    }
}

/// A constructor input cannot follow a view model either.
#[elwindui::component(inherits crate::LocalBase)]
struct Following {
    #[bindable]
    vm: std::rc::Rc<Labels>,
    body: view! {
        title: vm.text
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl Following {}

fn main() {}
