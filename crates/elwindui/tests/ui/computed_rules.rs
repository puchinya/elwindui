//! Issue #468: what `#[computed]` rejects.
use std::rc::Rc;

use elwindui::component;

#[elwindui::viewmodel]
mod models {
    pub struct Model {
        #[observable(default = 1)]
        count: i32,
    }

    impl Model {
        async fn load(&self) -> i32 {
            count
        }
    }
}

#[elwindui::viewmodel]
mod cyclic {
    pub struct Cyclic {
        #[computed(expr = b + 1)]
        a: i32,
        #[computed(expr = a + 1)]
        b: i32,
    }
}

#[elwindui::viewmodel]
mod counters {
    pub struct Counter {
        #[observable(default = 1)]
        count: i32,
    }
}

#[component(inherits VerticalLayout)]
struct GetterCall {
    #[bindable]
    vm: Rc<Counter>,
    #[computed(expr = vm.count() * 2)]
    doubled: i32,
    body: view! { TextBlock { text: format!("{doubled}") } },
}

#[component(inherits VerticalLayout)]
struct OtherGetterCalls {
    #[bindable]
    vm: Rc<Counter>,
    #[computed(expr = vm.clone().count())]
    cloned: i32,
    #[computed(expr = Rc::clone(&vm).count() + (&vm).count())]
    shared: i32,
    #[computed(expr = { let other = &vm; other.count() })]
    renamed: i32,
    body: view! { TextBlock { text: format!("{cloned}{shared}{renamed}") } },
}

#[component]
struct WithoutView {
    #[bindable]
    vm: Rc<Counter>,
    #[computed(expr = vm.count * 2)]
    doubled: i32,
}

#[component]
struct WithoutBase {
    #[overrides]
    #[computed(expr = 1)]
    total: i32,
}

#[component(inherits VerticalLayout)]
struct Base {
    #[prop(default = 1)]
    amount: i32,
    #[computed(expr = amount + 1)]
    total: i32,
    body: view! { TextBlock { text: format!("{total}") } },
}

#[component]
impl Base {}

#[component(inherits crate::Base)]
struct NotComputed {
    #[overrides]
    #[computed(expr = 1)]
    missing: i32,
    #[overrides]
    #[computed(expr = "1".to_string())]
    total: String,
    body: view! { TextBlock { text: "b" } },
}

#[component]
impl NotComputed {}

fn main() {}
