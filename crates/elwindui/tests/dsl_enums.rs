//! Issue #468: `values()` and `label()` of a `#[elwindui::dsl_enum]` (`docs/specs/dsl_spec.md` §7).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::ui::{TextBlock, UIElementExt};
use elwindui_external_component_fixture::ExternalMode;

fn texts(view: &dyn UIElementExt) -> Vec<String> {
    view.visual_children()
        .iter()
        .map(|child| {
            let block = child.as_any().downcast_ref::<TextBlock>();
            block.expect("a row is a text").text.borrow().clone()
        })
        .collect()
}

/// The example of the specification: an enum that is not even `Clone`.
mod specification {
    use super::*;

    #[elwindui::dsl_enum]
    enum ThemeMode {
        #[label(t!("enum-theme-light"))]
        Light,
        #[label(t!("enum-theme-dark"))]
        Dark,
        Auto,
    }

    #[component(inherits VerticalLayout)]
    struct ThemeModeList {
        body: view! {
            for m in ThemeMode::values() {
                TextBlock { text: m.label() }
            }
        },
    }

    #[component]
    impl ThemeModeList {}

    #[test]
    fn every_member_has_a_row_with_its_label() {
        elwindui::i18n::init("enum-theme-light = Bright\nenum-theme-dark = Night\n", "en");
        assert_eq!(texts(&*ThemeModeList::new()), ["Bright", "Night", "Auto"]);
    }
}

#[elwindui::dsl_enum]
#[derive(Clone, Copy, PartialEq, Debug)]
enum Level {
    Debug = 30,
    #[label("information")]
    Info = 10,
    #[cfg(any())]
    Removed,
    #[cfg(all())]
    Error = 20,
}

#[component(inherits VerticalLayout)]
struct LevelPicker {
    #[prop(default = Level::Info)]
    picked: Level,
    body: view! {
        for level in Level::values() {
            TextBlock { text: level.label() }
            if level == picked {
                TextBlock { text: format!("*{}", level.label()) }
            }
        }
        for mode in ExternalMode::values() {
            TextBlock { text: mode.label() }
        }
    },
}

#[component]
impl LevelPicker {}

#[test]
fn values_keep_the_order_of_the_declaration_and_rows_follow_the_view() {
    assert_eq!(Level::values(), [Level::Debug, Level::Info, Level::Error]);
    let view = LevelPicker::new();
    assert_eq!(
        texts(&*view),
        [
            "Debug",
            "information",
            "*information",
            "Error",
            "First",
            "the second"
        ]
    );
    view.set_picked(Level::Error);
    assert_eq!(
        texts(&*view),
        [
            "Debug",
            "information",
            "Error",
            "*Error",
            "First",
            "the second"
        ]
    );
}
