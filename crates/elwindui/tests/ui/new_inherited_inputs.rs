// Issue #464: `new!` names the inherited input that is missing, unknown, given twice or not one.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

use elwindui::component;

#[component(inherits VerticalLayout)]
struct Base {
    #[param]
    name: String,
    #[prop(default = String::new())]
    note: String,
    #[state(default = 0)]
    count: i32,
    body: view! { TextBlock { text: format!("{name}{note}{count}") } },
}

#[component]
impl Base {}

#[component(inherits crate::Base)]
struct Card {
    #[state(default = 0)]
    own_count: i32,
    body: view! {},
}

#[component]
impl Card {}

fn missing() {
    let _ = elwindui::new!(Card(note: "x"));
}

fn unknown() {
    let _ = elwindui::new!(Card(name: "x", nothing: 1));
}

fn twice() {
    let _ = elwindui::new!(Card(name: "x", name: "y"));
}

fn own_state() {
    let _ = elwindui::new!(Card(name: "x", own_count: 1));
}

fn inherited_state() {
    let _ = elwindui::new!(Card(name: "x", count: 1));
}

fn main() {}
