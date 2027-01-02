//! A content property that holds one element or a `Vec`, written by name together with a nested element (Issue #326): the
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

#[elwindui::component(inherits VerticalLayout)]
struct VecTwice {
    #[param]
    given: Vec<std::rc::Rc<elwindui_external_component_fixture::ExternalProbeItem>>,
    body: view! {
        elwindui_external_component_fixture::ExternalProbeTabs {
            children: given
            elwindui_external_component_fixture::ExternalProbeItem {}
        }
    },
}

#[elwindui::component]
impl VecTwice {}

fn main() {}
