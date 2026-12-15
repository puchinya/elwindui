//! Issue #362: a Control-derived component declares its own settings (`tab_stop`, handlers,
//! `#[shortcut]`) in `body: view! { .. }`; its ControlTemplate holds only the visual tree. The
//! Control is then its own single focus target, so `focus()`-style programmatic focus and Tab
//! traversal deliver got-focus to the same element.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::focus::{FocusDirection, FocusTracker};
use elwindui::core::input::FocusState;
use elwindui::core::ui::{ControlExt as _, UIElementExt};
use elwindui::template_view;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static GOT_FOCUS: Cell<u32> = const { Cell::new(0) };
    static ORDER: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

fn got_focus_count() -> u32 {
    GOT_FOCUS.with(Cell::get)
}

fn reset() {
    GOT_FOCUS.with(|count| count.set(0));
    ORDER.with(|order| order.borrow_mut().clear());
}

fn take_order() -> Vec<&'static str> {
    ORDER.with(|order| std::mem::take(&mut *order.borrow_mut()))
}

/// The `DrawnTabStop` shape from #358: a self-drawn tab stop whose focus behavior is the Control's.
#[elwindui::component(inherits ContentControl)]
struct SlotTabStop {
    #[prop(default = "D".to_string())]
    label: String,
    #[prop(default = 0)]
    focus_count: u32,
    #[prop(default = false)]
    is_checked: bool,

    // `#[shortcut]` first: a leading attribute annotation is a body setting, not a `let`.
    body: view! {
        #[shortcut("Ctrl+D")]
        on_tapped: |e| { is_checked = !is_checked }
        tab_stop: true
        on_got_focus: || {
            GOT_FOCUS.with(|count| count.set(count.get() + 1));
            focus_count = focus_count + 1
        }
    },

    template: template_view!(|templated_parent: Self| {
        HorizontalLayout {
            TextBlock { text: label }
        }
    }),
}

#[elwindui::component]
impl SlotTabStop {}

#[elwindui::component(inherits VerticalLayout)]
struct SlotUseSite {
    body: view! {
        #[id("default_stop")]
        let default_stop = SlotTabStop { label: "default" };
        #[id("opted_out")]
        let opted_out = SlotTabStop { label: "opted out", tab_stop: false };

        default_stop
        opted_out
    },
}

#[elwindui::component]
impl SlotUseSite {}

#[elwindui::component(inherits ContentControl)]
struct SlotBase {
    body: view! {
        tab_stop: true
        on_got_focus: || { ORDER.with(|order| order.borrow_mut().push("base")) }
    },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "base" } }),
}

#[elwindui::component]
impl SlotBase {}

#[elwindui::component(inherits crate::SlotBase)]
struct SlotDerived {
    body: view! {
        tab_stop: false
        on_got_focus: || { ORDER.with(|order| order.borrow_mut().push("derived")) }
    },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "derived" } }),
}

#[elwindui::component]
impl SlotDerived {}

#[elwindui::component(inherits VerticalLayout)]
struct SlotDerivedUseSite {
    body: view! {
        #[id("derived")]
        let derived = SlotDerived { tab_stop: true };

        derived
    },
}

#[elwindui::component]
impl SlotDerivedUseSite {}

fn template_root(control: &SlotTabStop) -> Rc<dyn UIElementExt> {
    assert!(control.apply_template(), "the default template applies");
    control
        .__template_root()
        .expect("an applied template has a root")
}

#[test]
fn programmatic_focus_reaches_the_control_and_the_template_root_is_not_a_tab_stop() {
    reset();
    let control = SlotTabStop::new();
    let root = template_root(&control);
    assert!(
        !root.is_tab_stop(),
        "the template root must not receive the Control's tab_stop"
    );

    let focus = FocusTracker::new();
    let target: Rc<dyn UIElementExt> = control.clone();
    assert!(focus.set_focus(&target, FocusState::Programmatic));
    assert_eq!(got_focus_count(), 1, "got-focus fires on the Control");
    assert_eq!(
        control.focus_count(),
        1,
        "a bare field write reaches the Control"
    );

    assert!(
        !focus.set_focus(&root, FocusState::Programmatic),
        "the template root is not a focus target of its own"
    );
    assert_eq!(got_focus_count(), 1);
}

#[test]
fn tab_traversal_reaches_the_same_single_focus_target() {
    reset();
    let control = SlotTabStop::new();
    let _ = template_root(&control);
    let focus = FocusTracker::new();
    let scope: Rc<dyn UIElementExt> = control.clone();

    assert!(focus.move_focus(&scope, FocusDirection::Next));
    let focused = focus.focused().expect("Tab focuses something");
    assert!(
        Rc::ptr_eq(&focused, &scope),
        "Tab traversal lands on the Control, not its template root"
    );
    assert_eq!(got_focus_count(), 1);

    // A second Tab wraps to the same single stop: no second focus target exists.
    focus.move_focus(&scope, FocusDirection::Next);
    assert!(Rc::ptr_eq(&focus.focused().expect("still focused"), &scope));
}

#[test]
fn control_settings_apply_before_the_template_is_applied() {
    reset();
    let control = SlotTabStop::new();
    assert!(
        control.__template_root().is_none() && control.visual_children().is_empty(),
        "the template is applied lazily"
    );
    assert!(control.is_tab_stop());

    let focus = FocusTracker::new();
    let target: Rc<dyn UIElementExt> = control.clone();
    assert!(focus.set_focus(&target, FocusState::Programmatic));
    assert_eq!(got_focus_count(), 1);
}

#[test]
fn control_settings_survive_an_environment_template_replacement() {
    reset();
    let environment = elwindui::core::environment::application_environment();
    environment.set_control_template::<SlotTabStop>(Some(template_view!(|parent: SlotTabStop| {
        TextBlock { text: "override" }
    })));
    let control = SlotTabStop::new();
    let root = template_root(&control);
    environment.set_control_template::<SlotTabStop>(None);

    assert!(control.is_tab_stop());
    assert!(!root.is_tab_stop());
    let focus = FocusTracker::new();
    let target: Rc<dyn UIElementExt> = control.clone();
    assert!(focus.set_focus(&target, FocusState::Programmatic));
    assert_eq!(got_focus_count(), 1);
}

#[test]
fn tapping_the_control_runs_its_own_handler() {
    let control = SlotTabStop::new();
    let _ = template_root(&control);
    let routed_args = elwindui::core::input::RoutedEventArgs::default();
    let target: Rc<dyn UIElementExt> = control.clone();
    elwindui::core::ui::dispatch_routed(
        &target,
        "on_tapped",
        &elwindui::core::input::TappedEventArgs {
            position: elwindui::core::base::Point { x: 1.0, y: 1.0 },
            modifiers: elwindui::core::input::KeyModifiers::default(),
        },
        &routed_args,
    );
    assert!(
        control.is_checked(),
        "the Control's own on_tapped toggles it"
    );
    // One declaration per enabled backend feature.
    let shortcuts = control.declared_shortcuts();
    assert!(
        !shortcuts.is_empty() && shortcuts.iter().all(|s| s.event_name == "on_tapped"),
        "`#[shortcut]` is declared on the Control itself"
    );
    let root = control.__template_root().expect("applied template root");
    assert!(
        root.declared_shortcuts().is_empty(),
        "never on the template root"
    );
}

#[test]
fn a_use_site_setting_overrides_the_body_setting() {
    let page = SlotUseSite::new();
    assert!(page.default_stop().is_tab_stop());
    assert!(
        !page.opted_out().is_tab_stop(),
        "a use-site `tab_stop: false` wins over the `body:` setting"
    );
}

#[test]
fn the_derived_body_setting_applies_after_the_base_one() {
    reset();
    let derived = SlotDerived::new();
    assert!(
        !derived.is_tab_stop(),
        "the derived `body:` setting wins over the base one"
    );
    let page = SlotDerivedUseSite::new();
    let used = page.derived();
    assert!(used.is_tab_stop(), "the use site wins over both");

    let focus = FocusTracker::new();
    let target: Rc<dyn UIElementExt> = used.clone();
    assert!(focus.set_focus(&target, FocusState::Programmatic));
    assert_eq!(take_order(), vec!["base", "derived"]);
}

// The generic paths the settings-only `body:` relies on, exercised on ordinary `body:` components: an inherited
// `UIElement` property/event is never dropped just because this expansion's `TypeInfo` cannot
// resolve the builtin ancestor that declares it.

#[elwindui::component(inherits VerticalLayout)]
struct PlainBase {
    body: view! {
        TextBlock { text: "base" }
    },
}

#[elwindui::component]
impl PlainBase {}

#[elwindui::component(inherits crate::PlainBase)]
struct PlainDerived {
    body: view! {
        tab_stop: true
        on_got_focus: || { ORDER.with(|order| order.borrow_mut().push("plain")) }
        TextBlock { text: "derived" }
    },
}

#[elwindui::component]
impl PlainDerived {}

#[elwindui::component(inherits VerticalLayout)]
struct PlainUseSite {
    body: view! {
        #[id("plain")]
        let plain = PlainBase { tab_stop: true, width: 33.0 };

        plain
    },
}

#[elwindui::component]
impl PlainUseSite {}

#[test]
fn use_site_inherited_properties_reach_a_generated_component() {
    let page = PlainUseSite::new();
    let plain = page.plain();
    assert!(plain.is_tab_stop());
    assert_eq!(plain.width(), Some(33.0));
}

#[test]
fn an_inherited_event_on_a_generated_base_root_is_wired() {
    reset();
    let derived = PlainDerived::new();
    let focus = FocusTracker::new();
    let target: Rc<dyn UIElementExt> = derived.clone();
    assert!(focus.set_focus(&target, FocusState::Programmatic));
    assert_eq!(take_order(), vec!["plain"]);
}

#[elwindui::component(inherits ContentControl)]
struct SlotReactive {
    #[prop(default = true)]
    focusable: bool,

    body: view! {
        tab_stop: focusable
    },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "reactive" } }),
}

#[elwindui::component]
impl SlotReactive {}

#[test]
fn a_control_setting_bound_to_an_own_field_follows_it() {
    let control = SlotReactive::new();
    assert!(control.is_tab_stop());
    control.set_focusable(false);
    assert!(
        !control.is_tab_stop(),
        "a `body:` setting reading a field updates like a `body:` top-level setting"
    );
}

#[elwindui::component(inherits VerticalLayout)]
struct SlotReactiveUseSite {
    body: view! {
        #[id("reactive")]
        let reactive = SlotReactive { tab_stop: false };

        reactive
    },
}

#[elwindui::component]
impl SlotReactiveUseSite {}

#[test]
fn a_use_site_value_overrides_a_field_bound_control_setting_until_the_field_changes() {
    let page = SlotReactiveUseSite::new();
    let reactive = page.reactive();
    assert!(
        !reactive.is_tab_stop(),
        "the use-site value wins at construction"
    );
    reactive.set_focusable(false);
    reactive.set_focusable(true);
    assert!(
        reactive.is_tab_stop(),
        "a later change of the bound field re-applies the `body:` setting"
    );
}
