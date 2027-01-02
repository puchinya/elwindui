//! As `content_written_twice.rs`, for an element declared in this crate.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits VerticalLayout)]
#[content(inner)]
struct Slot {
    #[param]
    inner: std::rc::Rc<dyn elwindui::core::ui::UIElementExt>,
    body: view! {
        Rectangle {}
    },
}

#[elwindui::component(inherits VerticalLayout)]
struct LocalTwice {
    body: view! {
        Slot {
            inner: Rectangle {}
            TextBlock { text: "a" }
        }
    },
}

#[elwindui::component(inherits VerticalLayout)]
#[content(items)]
struct Items {
    #[param]
    items: Vec<std::rc::Rc<dyn elwindui::core::ui::UIElementExt>>,
    body: view! {
        Rectangle {}
    },
}

#[elwindui::component(inherits VerticalLayout)]
struct LocalVecTwice {
    #[param]
    given: Vec<std::rc::Rc<dyn elwindui::core::ui::UIElementExt>>,
    body: view! {
        Items {
            items: given
            TextBlock { text: "a" }
        }
    },
}

fn main() {}
