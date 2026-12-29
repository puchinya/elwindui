//! `#[id]` accessors called from ordinary code (Issue #421). The functions below are deliberately
//! not tests: rust-analyzer skips `#[test]` bodies, so only code like this shows whether its
//! expansion has the accessors too.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::ui::UIElementExt as _;
#[allow(unused_imports)]
use elwindui_external_component_fixture::{ExternalProbeItem, ExternalProbeItemExt as _};
use std::rc::Rc;

#[elwindui::component(inherits VerticalLayout)]
pub struct IdBadge {
    #[prop(default = String::new())]
    caption: String,
    body: view! { TextBlock { text: caption } },
}

#[elwindui::component]
impl IdBadge {}

/// A component of this crate with the name of a builtin element.
#[elwindui::component(inherits VerticalLayout)]
pub struct Border {
    #[prop(default = String::new())]
    local_caption: String,
    body: view! { TextBlock { text: local_caption } },
}

#[elwindui::component]
impl Border {}

#[elwindui::component(inherits VerticalLayout)]
pub struct IdHost {
    body: view! {
        #[id("builtin")]
        let builtin = TextBlock { text: "builtin" };
        #[id("local")]
        let local = IdBadge { caption: "local" };
        #[id("same_name")]
        let same_name = Border { local_caption: "same name" };
        #[id("external")]
        let external = elwindui_external_component_fixture::ExternalProbeItem { title: "external" };

        builtin
        local
        same_name
        external
    },
}

#[elwindui::component]
impl IdHost {}

fn builtin(host: &IdHost) -> Rc<elwindui::ui::TextBlock> {
    host.builtin()
}

fn local(host: &IdHost) -> Rc<IdBadge> {
    host.local()
}

fn same_name(host: &IdHost) -> Rc<Border> {
    host.same_name()
}

fn external(host: &IdHost) -> Rc<ExternalProbeItem> {
    host.external()
}

/// Other types with a builtin's name are not elements: the accessor returns the builtin. A
/// component imported from another module is one.
mod names_in_scope {
    #[allow(unused_imports)]
    use super::{IdBadge, IdBadgeExt as _};
    use elwindui_external_component_fixture::ExternalProbeItem as HorizontalLayout;
    use std::rc::Rc;

    pub struct TextBlock;

    #[elwindui::component(inherits VerticalLayout)]
    pub struct CollidingHost {
        body: view! {
            #[id("label")]
            let label = TextBlock { text: "builtin" };
            #[id("row")]
            let row = HorizontalLayout { spacing: 4.0 };
            #[id("imported")]
            let imported = IdBadge { caption: "imported" };

            label
            row
            imported
        },
    }

    #[elwindui::component]
    impl CollidingHost {}

    pub fn label(host: &CollidingHost) -> Rc<elwindui::ui::TextBlock> {
        host.label()
    }

    pub fn row(host: &CollidingHost) -> Rc<elwindui::ui::HorizontalLayout> {
        host.row()
    }

    pub fn imported(host: &CollidingHost) -> Rc<super::IdBadge> {
        host.imported()
    }

    pub fn plain_types() -> (TextBlock, Option<Rc<HorizontalLayout>>) {
        (TextBlock, None)
    }
}

#[test]
fn other_types_with_a_builtin_name_do_not_change_an_accessor() {
    use names_in_scope::*;
    let host = CollidingHost::new();
    let children = host.visual_children();
    assert_eq!(children.len(), 3);
    assert_eq!(
        label(&host).render_group_id(),
        children[0].render_group_id()
    );
    assert_eq!(row(&host).render_group_id(), children[1].render_group_id());
    assert_eq!(imported(&host).caption(), "imported");
    let _ = plain_types();
}

#[test]
fn accessors_return_the_mounted_elements() {
    let host = IdHost::new();
    assert_eq!(local(&host).caption(), "local");
    assert_eq!(same_name(&host).local_caption(), "same name");
    assert_eq!(external(&host).title(), "external");
    let parent = builtin(&host).visual_parent().expect("mounted");
    assert!(parent.as_any().is::<IdHost>());
}
