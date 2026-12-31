// Issue #464: an arm binding may not take a name that the view reads outside the arm, and a row
// may not bind a control to anything but its item. Both hold for what a component inherits.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::ui::ContentControl;
use std::rc::Rc;

#[elwindui::viewmodel]
mod models {
    pub struct Model {
        #[observable(default = String::new())]
        label: String,
        #[observable(default = None)]
        selected: Option<String>,
        #[observable(default = vec![1])]
        lines: Vec<i32>,
    }
}

#[component(inherits VerticalLayout)]
struct Base {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = None)]
    tail: Option<String>,
    body: view! { TextBlock { text: model.label } },
}

#[component]
impl Base {}

#[component(inherits crate::Base)]
struct InItsOwnSubject {
    body: view! {
        if let Some(model) = model.selected { TextBlock { text: model } }
    },
}

#[component(inherits crate::Base)]
struct BesideTheArm {
    #[bindable]
    other: Rc<Model>,
    body: view! {
        TextBlock { text: format!("{tail:?}") }
        if let Some(tail) = other.selected { TextBlock { text: tail } }
    },
}

#[component(inherits crate::Base)]
struct InADeferredView {
    body: view! {
        TextBlock {
            context_popup: view! {
                VerticalLayout {
                    if let Some(model) = model.selected { TextBlock { text: model } }
                }
            }
        }
    },
}

#[component(inherits crate::Base)]
struct TwoWayInARow {
    body: view! {
        for line in model.lines { TextArea { text <=> model.label } }
    },
}

fn in_a_template(name: Option<String>) {
    let _: elwindui::core::ui::ControlTemplate<ContentControl> = elwindui::template_view!(|control: ContentControl| {
        VerticalLayout { if let Some(name) = name { TextBlock { text: name } } }
    });
}

fn main() {}
