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

#[test]
fn accessors_return_the_mounted_elements() {
    let host = IdHost::new();
    assert_eq!(local(&host).caption(), "local");
    assert_eq!(same_name(&host).local_caption(), "same name");
    assert_eq!(external(&host).title(), "external");
    let parent = builtin(&host).visual_parent().expect("mounted");
    assert!(parent.as_any().is::<IdHost>());
}
