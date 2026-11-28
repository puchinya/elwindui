// Issue #138: a replaceable ControlTemplate's subscriptions are owned by the TemplateProperty
// runtime, so a store owner path there would never update — it is rejected rather than going
// stale (`docs/specs/dsl_spec.md` §9).
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

#[elwindui::store]
mod template_store {
    pub struct TemplateStore {
        #[observable(default = 0i32)]
        count: i32,
    }
}

#[elwindui::component(inherits ContentControl)]
struct TemplatedStoreReader {
    template: template_view!(|templated_parent: Self| {
        TextBlock { text: format!("{}", TemplateStore::instance().count) }
    }),
}

#[elwindui::component]
impl TemplatedStoreReader {}

fn main() {}
