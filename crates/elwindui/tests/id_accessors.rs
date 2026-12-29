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

#[elwindui::component(inherits VerticalLayout)]
pub struct Border {
    #[prop(default = String::new())]
    local_caption: String,
    body: view! { TextBlock { text: local_caption } },
}

#[elwindui::component]
impl Border {}

/// A component with the name of a builtin element. It can have no view of its own, and only a path
/// names it: real generation cannot build an unqualified `Slider` next to it.
#[elwindui::component(inherits VerticalLayout)]
pub struct Slider {
    #[prop(default = String::new())]
    local_caption: String,
}

#[elwindui::component]
impl Slider {}

#[elwindui::component(inherits VerticalLayout)]
pub struct IdHost {
    body: view! {
        #[id("builtin")]
        let builtin = TextBlock { text: "builtin" };
        #[id("local")]
        let local = IdBadge { caption: "local" };
        #[id("same_name")]
        let same_name = self::Slider { local_caption: "same name" };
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

fn same_name(host: &IdHost) -> Rc<Slider> {
    host.same_name()
}

fn external(host: &IdHost) -> Rc<ExternalProbeItem> {
    host.external()
}

/// An unqualified element with a builtin's name is the builtin, whatever else has that name in the
/// module: an ordinary type, an external component, or another component's alias. Any other name is
/// what the module imports.
mod names_in_scope {
    #[allow(unused_imports)]
    use super::{
        Border, BorderExt as _, IdBadge, IdBadge as Grid, IdBadgeExt as _, Slider, SliderExt as _,
    };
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
            #[id("grid")]
            let grid = Grid { width: 10.0 };
            #[id("imported")]
            let imported = IdBadge { caption: "imported" };
            #[id("imported_border")]
            let imported_border = Border { local_caption: "imported border" };
            #[id("local_slider")]
            let local_slider = super::Slider { local_caption: "local slider" };

            label
            row
            grid
            imported
            imported_border
            local_slider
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

    pub fn grid(host: &CollidingHost) -> Rc<elwindui::ui::Grid> {
        host.grid()
    }

    pub fn imported_border(host: &CollidingHost) -> Rc<super::Border> {
        host.imported_border()
    }

    pub fn local_slider(host: &CollidingHost) -> Rc<super::Slider> {
        host.local_slider()
    }

    pub fn plain_types() -> (
        TextBlock,
        Option<Rc<HorizontalLayout>>,
        Option<Rc<Grid>>,
        Option<Rc<Slider>>,
    ) {
        (TextBlock, None, None, None)
    }
}

#[test]
fn other_types_with_a_builtin_name_do_not_change_an_accessor() {
    use names_in_scope::*;
    let host = CollidingHost::new();
    let children = host.visual_children();
    assert_eq!(children.len(), 6);
    assert_eq!(
        label(&host).render_group_id(),
        children[0].render_group_id()
    );
    assert_eq!(row(&host).render_group_id(), children[1].render_group_id());
    assert_eq!(grid(&host).render_group_id(), children[2].render_group_id());
    assert_eq!(imported(&host).caption(), "imported");
    assert_eq!(imported_border(&host).local_caption(), "imported border");
    assert_eq!(local_slider(&host).local_caption(), "local slider");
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
