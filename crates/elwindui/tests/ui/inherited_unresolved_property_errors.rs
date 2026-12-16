// Issue #362: a generated component forwards a property it inherits from an ancestor it cannot
// resolve to that ancestor through its props macro. A name no ancestor declares, and a `<=>` on
// an inherited property that is not two-way (on an element or from a `for` item), are still
// compile errors.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits elwindui::core::ui::Control)]
#[prop(label: String)]
pub struct RawLabelControl {
    label: std::cell::RefCell<String>,
}

#[elwindui::component]
impl RawLabelControl {
    fn set_label(&self, label: &str) {
        *self.label.borrow_mut() = label.to_string();
    }

    fn construct() -> Self {
        Self {
            base: elwindui::core::ui::Control::construct(),
            label: std::cell::RefCell::new(String::new()),
        }
    }
}

#[elwindui::component(inherits crate::RawLabelControl)]
struct GeneratedLabelLeaf {
    template: template_view!(|templated_parent: Self| { TextBlock { text: "leaf" } }),
}

#[elwindui::component]
impl GeneratedLabelLeaf {}

#[elwindui::component(inherits VerticalLayout)]
struct UnknownInheritedName {
    body: view! {
        GeneratedLabelLeaf { no_such_property: 1 }
    },
}

#[elwindui::component]
impl UnknownInheritedName {}

#[elwindui::component(inherits VerticalLayout)]
struct NotTwoWayInherited {
    #[prop(default = String::new())]
    text: String,

    body: view! {
        GeneratedLabelLeaf { label <=> text }
    },
}

#[elwindui::component]
impl NotTwoWayInherited {}

#[elwindui::viewmodel]
mod label_row {
    pub struct LabelRow {
        #[observable(default = String::new())]
        text: String,
    }
}

#[elwindui::viewmodel]
mod label_rows {
    use super::LabelRow;

    pub struct LabelRows {
        #[observable(default = Vec::new())]
        rows: Vec<LabelRow>,
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct NotTwoWayInheritedForItem {
    #[bindable]
    vm: std::rc::Rc<LabelRows>,

    body: view! {
        for row in vm.rows {
            GeneratedLabelLeaf { label <=> row.text }
        }
    },
}

#[elwindui::component]
impl NotTwoWayInheritedForItem {}

fn main() {}
