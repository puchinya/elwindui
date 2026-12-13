// `docs/specs/dsl_spec.md` §5: a `for` item template is literal elements only, so an `if`, a
// `match` or an `if let` anywhere inside it — also inside an element given as an attribute value —
// is rejected with a diagnostic (not an internal error).
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

#[elwindui::viewmodel]
mod rows {
    pub struct Rows {
        #[observable(default = Vec::new())]
        items: Vec<std::rc::Rc<Rows>>,

        #[observable(default = false)]
        flag: bool,

        #[observable(default = None)]
        selected: Option<std::rc::Rc<Rows>>,
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct IfInForItem {
    #[bindable]
    vm: std::rc::Rc<Rows>,

    body: view! {
        VerticalLayout {
            for row in vm.items {
                VerticalLayout {
                    if vm.flag {
                        TextBlock { text: "flag" }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl IfInForItem {}

#[elwindui::component(inherits VerticalLayout)]
struct IfLetInForItem {
    #[bindable]
    vm: std::rc::Rc<Rows>,

    body: view! {
        VerticalLayout {
            for row in vm.items {
                HorizontalLayout {
                    if let Some(selected) = vm.selected {
                        TextBlock { text: "selected" }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl IfLetInForItem {}

#[elwindui::component(inherits ContentControl)]
struct IfInTemplateForItem {
    #[bindable]
    vm: std::rc::Rc<Rows>,

    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            for row in vm.items {
                VerticalLayout {
                    if vm.flag {
                        TextBlock { text: "flag" }
                    }
                }
            }
        }
    }),
}

#[elwindui::component]
impl IfInTemplateForItem {}

#[elwindui::component(inherits VerticalLayout)]
struct IfInForItemAttributeElement {
    #[bindable]
    vm: std::rc::Rc<Rows>,

    body: view! {
        VerticalLayout {
            for row in vm.items {
                TextBlock {
                    text: "row",
                    context_menu: Menu {
                        if vm.flag {
                            MenuItem { text: "flag" }
                        }
                    },
                }
            }
        }
    },
}

#[elwindui::component]
impl IfInForItemAttributeElement {}

fn main() {}
