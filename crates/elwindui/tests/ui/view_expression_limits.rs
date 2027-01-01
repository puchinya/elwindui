//! Issue #468: what a `view!` cannot follow or does not take is explained.
use std::rc::Rc;

use elwindui::component;

#[elwindui::viewmodel]
mod models {
    use std::rc::Rc;
    pub struct Item {
        #[observable(default = 1)]
        count: i32,
        #[observable(default = Vec::new())]
        items: Vec<Rc<Item>>,
        #[observable(default = None)]
        child: Option<Rc<Item>>,
    }
}

fn place(count: i32) -> i32 {
    count
}

#[component(inherits Grid)]
struct AttachedCall {
    #[bindable]
    vm: Rc<Item>,
    body: view! { TextBlock { Grid::row: place(vm.count), text: "a" } },
}

#[component(inherits VerticalLayout)]
struct Guarded {
    #[prop(default = 1)]
    a: i32,
    body: view! { match a { n if n > 1 => { TextBlock { text: "a" } } _ => {} } },
}

#[component(inherits VerticalLayout)]
struct Alternatives {
    #[prop(default = 1)]
    a: i32,
    body: view! { match a { 1 | 2 => { TextBlock { text: "a" } } _ => {} } },
}

#[component(inherits VerticalLayout)]
struct Chained {
    #[prop(default = None)]
    o: Option<i32>,
    #[prop(default = 1)]
    a: i32,
    body: view! { if let Some(x) = o && a > 1 { TextBlock { text: format!("{x}") } } },
}

#[component(inherits VerticalLayout)]
struct PopupInRow {
    #[bindable]
    vm: Rc<Item>,
    body: view! {
        for it in vm.items {
            TextBlock {
                text: "a"
                context_popup: view! { TextBlock { text: format!("{}", it.count) } }
            }
        }
    },
}

#[component(inherits VerticalLayout)]
struct PopupInArm {
    #[bindable]
    vm: Rc<Item>,
    body: view! {
        if let Some(c) = vm.child {
            TextBlock {
                text: "a"
                context_popup: view! { TextBlock { text: format!("{}", c.count) } }
            }
        }
    },
}

fn main() {}
