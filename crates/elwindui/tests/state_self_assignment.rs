//! A click closure that assigns a state from its own current value (`n = 1 - n`) must not
//! keep the state's `RefCell` borrowed while the setter runs.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::accessibility::AccessibilityAction;
use elwindui::core::ui::UIElementExt;

#[elwindui::component(inherits VerticalLayout)]
struct SelfAssignView {
    #[state(default = 1)]
    pick: u8,
    #[state(default = String::from("a"))]
    label: String,

    body: view! {
        #[id("flip")]
        let flip = Button { text: "flip", on_click: || { pick = 1 - pick; } };
        #[id("grow")]
        let grow = Button { text: "grow", on_click: || { label = format!("{}a", label); } };
        VerticalLayout { flip grow }
    },
}

#[elwindui::component]
impl SelfAssignView {}

#[test]
fn a_click_closure_assigns_a_state_from_its_own_value() {
    let view = elwindui::new!(SelfAssignView());
    assert!(
        view.flip()
            .perform_accessibility_action(AccessibilityAction::Activate)
    );
    assert_eq!(view.pick(), 0);
    assert!(
        view.flip()
            .perform_accessibility_action(AccessibilityAction::Activate)
    );
    assert_eq!(view.pick(), 1);
    assert!(
        view.grow()
            .perform_accessibility_action(AccessibilityAction::Activate)
    );
    assert_eq!(view.label(), "aa");
}
