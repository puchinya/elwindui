//! A second external component crate used only through a Cargo dependency alias.

use elwindui::component;

#[component(inherits Control)]
pub struct AliasedExternalProbe {
    #[param]
    label: String,
    template: template_view!(|templated_parent: Self| { TextBlock { text: label } }),
}

#[component]
impl AliasedExternalProbe {}
