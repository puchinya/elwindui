// Issue #310 addendum D6: a default template that uses its parent alias beyond template-property
// reads and `set_*` writes (here: as the concrete `Rc<OpaqueTemplateBase>`) cannot be instantiated
// for a derived target. A derived Control that authors no template of its own is a compile error
// asking it to declare one, instead of rendering nothing (the pre-#310 behavior).
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits elwindui_template_capability_fixture::OpaqueTemplateBase)]
pub struct TemplateLessOverOpaque {}

#[elwindui::component]
impl TemplateLessOverOpaque {}

fn main() {}
