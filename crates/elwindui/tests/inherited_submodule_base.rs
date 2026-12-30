//! Issue #445: a derived Component uses the fields of a user-defined base that lives in a
//! submodule. The base is re-exported only by the module that exposes it (`panels`), never at the
//! crate root, and nothing here imports a generated trait: the generated code must resolve the
//! inherited accessors by itself. Do not add `pub use panels::*;` to this file.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

mod panels {
    mod panel {
        #[elwindui::component(inherits VerticalLayout)]
        pub struct SubmodulePanel {
            #[prop(default = "before".to_string())]
            heading: String,
            #[prop(default = 1)]
            count: i32,
            #[prop(default = false)]
            flag: bool,
            #[param(default = "param".to_string())]
            caption: String,

            body: view! {
                TextBlock { text: heading }
            },
        }

        #[elwindui::component]
        impl SubmodulePanel {}
    }

    mod middle {
        #[elwindui::component(inherits crate::panels::SubmodulePanel)]
        pub struct SubmoduleMiddlePanel {
            #[prop(default = 0)]
            middle_only: i32,
        }

        #[elwindui::component]
        impl SubmoduleMiddlePanel {}
    }

    pub use middle::*;
    pub use panel::*;
}

fn text_of(block: &elwindui::ui::TextBlock) -> String {
    block.text.borrow().clone()
}

fn tap(target: std::rc::Rc<dyn elwindui::core::ui::UIElementExt>) {
    let routed_args = elwindui::core::input::RoutedEventArgs::default();
    elwindui::core::ui::dispatch_routed(
        &target,
        "on_tapped",
        &elwindui::core::input::TappedEventArgs {
            position: elwindui::core::base::Point { x: 1.0, y: 1.0 },
            modifiers: elwindui::core::input::KeyModifiers::default(),
        },
        &routed_args,
    );
}

fn heading_of(base: &panels::SubmodulePanel) -> String {
    <panels::SubmodulePanel as panels::SubmodulePanelExt>::heading(base)
}

/// Reads only from raw Rust (`format!`), as in the report.
#[elwindui::component(inherits crate::panels::SubmodulePanel)]
struct LoudPanel {
    body: view! {
        #[id("loud_label")]
        let loud_label = TextBlock { text: format!("{heading}!") };

        loud_label
    },
}

#[elwindui::component]
impl LoudPanel {}

#[test]
fn derived_view_reads_a_field_of_a_submodule_base() {
    let panel = LoudPanel::new();
    assert_eq!(text_of(&panel.loud_label()), "before!");
    <panels::SubmodulePanel as panels::SubmodulePanelExt>::set_heading(
        &panel.base,
        "external".to_string(),
    );
    assert_eq!(text_of(&panel.loud_label()), "external!");
}

#[elwindui::component(inherits crate::panels::SubmodulePanel)]
struct WritingPanel {
    body: view! {
        #[id("write_label")]
        let write_label = TextBlock {
            text: heading,
            on_tapped: |_event| {
                heading = "after".to_string();
                count += 10;
            },
        };
        #[id("count_label")]
        let count_label = TextBlock { text: format!("{count}/{caption}") };

        VerticalLayout {
            write_label
            count_label
            if flag {
                TextBlock { text: "flagged" }
            }
        }
    },
}

#[elwindui::component]
impl WritingPanel {}

#[test]
fn derived_handler_writes_fields_of_a_submodule_base() {
    let panel = WritingPanel::new();
    assert_eq!(text_of(&panel.count_label()), "1/param");
    tap(panel.write_label());
    assert_eq!(heading_of(&panel.base), "after");
    assert_eq!(text_of(&panel.write_label()), "after");
    assert_eq!(text_of(&panel.count_label()), "11/param");
}

/// Two hops, both in the submodule: `heading` is declared by the base of the base.
#[elwindui::component(inherits crate::panels::SubmoduleMiddlePanel)]
struct LeafPanel {
    body: view! {
        #[id("leaf_label")]
        let leaf_label = TextBlock {
            text: format!("{heading}/{middle_only}"),
            on_tapped: |_event| {
                heading = format!("{heading}+");
                middle_only += 1;
            },
        };

        leaf_label
    },
}

#[elwindui::component]
impl LeafPanel {}

#[test]
fn multi_hop_derived_view_uses_fields_of_submodule_ancestors() {
    let leaf = LeafPanel::new();
    assert_eq!(text_of(&leaf.leaf_label()), "before/0");
    tap(leaf.leaf_label());
    assert_eq!(heading_of(&leaf.base.base), "before+");
    assert_eq!(text_of(&leaf.leaf_label()), "before+/1");
}

/// The view sets, on its root, a Prop, a defaulted Param and a builtin property.
#[elwindui::component(inherits crate::panels::SubmoduleMiddlePanel)]
struct PresetPanel {
    body: view! {
        heading: "preset"
        flag: true
        caption: "given"
        spacing: 3.0
        TextBlock { text: format!("{caption}/{flag}") }
    },
}

#[elwindui::component]
impl PresetPanel {}

#[test]
fn derived_root_sets_initial_values_of_submodule_ancestors() {
    let preset = PresetPanel::new();
    assert_eq!(heading_of(&preset.base.base), "preset");
    let children = elwindui::core::ui::UIElementExt::visual_children(&*preset);
    let label = children
        .last()
        .and_then(|child| child.as_any().downcast_ref::<elwindui::ui::TextBlock>())
        .expect("the derived view's own TextBlock follows the base's children");
    assert_eq!(text_of(label), "given/true");
}

/// The base lives in a submodule of another crate.
#[elwindui::component(inherits elwindui_external_component_fixture::nested_base::ExternalNestedBase)]
struct CrossCrateNestedDerived {
    body: view! {
        #[id("cross_label")]
        let cross_label = TextBlock {
            text: format!("{heading}!"),
            on_tapped: |_event| {
                heading = "tapped".to_string();
            },
        };

        cross_label
    },
}

#[elwindui::component]
impl CrossCrateNestedDerived {}

#[test]
fn derived_view_uses_fields_of_a_base_in_another_crates_submodule() {
    let derived = CrossCrateNestedDerived::new();
    assert_eq!(text_of(&derived.cross_label()), "nested!");
    tap(derived.cross_label());
    assert_eq!(text_of(&derived.cross_label()), "tapped!");
}
