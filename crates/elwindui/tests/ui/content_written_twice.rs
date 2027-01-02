//! A one-slot content property written by name together with a nested element (Issue #326): the
//! nested element would silently replace the named value.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits Window)]
struct HostTwice {
    body: view! {
        content: Rectangle {}
        TextBlock { text: "a" }
    },
}

#[elwindui::component]
impl HostTwice {}

#[elwindui::component(inherits VerticalLayout)]
struct NodeTwice {
    #[prop(default = false)]
    flag: bool,

    body: view! {
        ScrollView {
            content: Rectangle {}
            if flag { TextBlock { text: "a" } } else { TextBlock { text: "b" } }
        }
    },
}

#[elwindui::component]
impl NodeTwice {}

fn main() {}
