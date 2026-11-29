// Issue #138: `Type::instance().field` is resolved through `StoreInstance`, so a type that merely
// has an inherent `instance()` (and is not a `#[elwindui::store]`) is rejected by rustc's trait
// check rather than by a type-name heuristic.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

pub struct NotAStore;

impl NotAStore {
    pub fn instance() -> std::rc::Rc<Self> {
        std::rc::Rc::new(NotAStore)
    }

    pub fn count(&self) -> i32 {
        0
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct ReadsNonStore {
    body: view! {
        TextBlock { text: format!("{}", NotAStore::instance().count) }
    },
}

#[elwindui::component]
impl ReadsNonStore {}

fn main() {}
