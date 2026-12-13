// Issue #360: a component's generated accessor must not shadow a method its base declares —
// `#[state] show` on a Window component would make `window.show()` read the field.
#![allow(unexpected_cfgs, macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits Window)]
struct ShadowingWindow {
    #[state(default = true)]
    show: bool,

    body: view! {
        title: "shadowing"
        content: TextBlock { text: "x" }
    },
}

#[elwindui::component]
impl ShadowingWindow {}

#[elwindui::component(inherits VerticalLayout)]
struct ShadowingPanel {
    #[state(default = 1.0)]
    width: f32,

    body: view! {
        TextBlock { text: "x" }
    },
}

#[elwindui::component]
impl ShadowingPanel {}

#[elwindui::component(inherits VerticalLayout)]
struct ShadowingIdPanel {
    body: view! {
        #[id("height")]
        let label = TextBlock { text: "x" };
        label
    },
}

#[elwindui::component]
impl ShadowingIdPanel {}

fn main() {}
