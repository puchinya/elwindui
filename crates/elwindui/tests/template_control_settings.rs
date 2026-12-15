//! Issue #362: a Control-derived component declares its own settings (`tab_stop`, handlers) in
//! `body: view! { .. }`; its ControlTemplate holds only the visual tree. The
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
    static SHORTCUT_TOGGLES: Cell<u32> = const { Cell::new(0) };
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
    // The Control's own argument-less event. A keyboard shortcut raises an event without event
    // arguments, so a use site puts `#[shortcut]` on this rather than on `on_tapped`.
    #[routed]
    on_toggle: fn(),

    body: view! {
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
        let default_stop = SlotTabStop {
            label: "default"
            #[shortcut("Ctrl+D")]
            on_toggle: || { SHORTCUT_TOGGLES.with(|count| count.set(count.get() + 1)) }
        };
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

/// The text of a `TextBlock` element, if `element` is one.
fn text_block_text(element: &Rc<dyn UIElementExt>) -> Option<String> {
    element
        .as_any()
        .downcast_ref::<elwindui::ui::TextBlock>()
        .map(|text| text.text.borrow().clone())
}

/// Which template a Control's applied root came from: the override's bare `TextBlock`, or the
/// default template's `HorizontalLayout { TextBlock { text: label } }`.
fn applied_template_marker(root: &Rc<dyn UIElementExt>) -> String {
    if let Some(text) = text_block_text(root) {
        return format!("override:{text}");
    }
    let children = root.visual_children();
    assert_eq!(
        children.len(),
        1,
        "the default template root holds one TextBlock"
    );
    format!(
        "default:{}",
        text_block_text(&children[0]).expect("the default template's TextBlock")
    )
}

/// AC2 within the supported template lifecycle: an Environment `ControlTemplate<C>` replaces the
/// component's default template when the template is first applied (runtime re-templating of an
/// already-applied Control is #83). The Control's `body:` settings and handlers are the same
/// whichever template was selected, and are never moved onto either root.
#[test]
fn control_settings_survive_an_environment_template_replacement() {
    reset();
    let environment = elwindui::core::environment::application_environment();

    let with_default = SlotTabStop::new();
    let default_root = template_root(&with_default);
    assert_eq!(applied_template_marker(&default_root), "default:D");

    environment.set_control_template::<SlotTabStop>(Some(template_view!(|parent: SlotTabStop| {
        TextBlock { text: "override" }
    })));
    let replaced = SlotTabStop::new();
    assert!(
        replaced.is_tab_stop(),
        "the settings apply before any template is selected"
    );
    let override_root = template_root(&replaced);
    environment.set_control_template::<SlotTabStop>(None);

    assert_eq!(
        applied_template_marker(&override_root),
        "override:override",
        "the Environment template replaced the default one"
    );
    assert!(
        !Rc::ptr_eq(&override_root, &default_root),
        "each Control has its own template root"
    );
    assert_eq!(
        applied_template_marker(&template_root(&SlotTabStop::new())),
        "default:D",
        "without the override the default template is selected again"
    );

    for (control, root) in [(&with_default, &default_root), (&replaced, &override_root)] {
        assert!(control.is_tab_stop(), "the setting is the Control's");
        assert!(!root.is_tab_stop(), "and never its template root's");
    }

    let focus = FocusTracker::new();
    let target: Rc<dyn UIElementExt> = replaced.clone();
    assert!(focus.set_focus(&target, FocusState::Programmatic));
    assert_eq!(
        got_focus_count(),
        1,
        "the Control's handler runs under the override"
    );
    assert_eq!(replaced.focus_count(), 1);
    assert!(
        !focus.set_focus(&override_root, FocusState::Programmatic),
        "the override root is not a focus target of its own"
    );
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
    let root = control.__template_root().expect("applied template root");
    assert!(root.declared_shortcuts().is_empty());
}

#[test]
fn a_use_site_shortcut_is_declared_on_the_control_and_raises_its_event() {
    let page = SlotUseSite::new();
    let control = page.default_stop();
    let root = template_root(&control);
    // One declaration per enabled backend feature.
    let shortcuts = control.declared_shortcuts();
    assert!(
        !shortcuts.is_empty() && shortcuts.iter().all(|s| s.event_name == "on_toggle"),
        "`#[shortcut]` is declared on the Control itself"
    );
    assert!(
        root.declared_shortcuts().is_empty(),
        "never on the template root"
    );
    let before = SHORTCUT_TOGGLES.with(Cell::get);
    let target: Rc<dyn UIElementExt> = control.clone();
    elwindui::core::ui::dispatch_routed(
        &target,
        "on_toggle",
        &(),
        &elwindui::core::input::RoutedEventArgs::default(),
    );
    assert_eq!(SHORTCUT_TOGGLES.with(Cell::get), before + 1);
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

// Owner paths read by `body:` settings: ordinary bindable observation and nested-owner rebinding.

#[elwindui::viewmodel]
mod slot_owner_document {
    pub struct SlotOwnerDocument {
        #[observable(default = 10.0f32)]
        width: f32,
    }
}

#[elwindui::viewmodel]
mod slot_owner_shell {
    pub struct SlotOwnerShell {
        #[observable(default = true)]
        focusable: bool,

        #[observable(default = SlotOwnerDocument::new())]
        document: std::rc::Rc<SlotOwnerDocument>,

        #[observable(default = 0i32)]
        unrelated: i32,
    }
}

#[elwindui::component(inherits ContentControl)]
struct SlotOwnerBound {
    #[bindable]
    shell: Rc<SlotOwnerShell>,

    body: view! {
        tab_stop: shell.focusable
        width: shell.document.width
    },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "owner" } }),
}

#[elwindui::component]
impl SlotOwnerBound {}

#[test]
fn a_control_setting_follows_a_bindable_owner_property() {
    let shell = SlotOwnerShell::new();
    let control = elwindui::new!(SlotOwnerBound(shell: Rc::clone(&shell)));
    assert!(control.is_tab_stop());
    let _ = control.apply_template();

    shell.set_focusable(false);
    assert!(
        !control.is_tab_stop(),
        "a bindable owner change re-syncs the setting"
    );
    shell.set_unrelated(1);
    assert!(
        !control.is_tab_stop(),
        "an unrelated property leaves it alone"
    );
    shell.set_focusable(true);
    assert!(control.is_tab_stop());
}

#[test]
fn a_control_setting_rebinds_when_its_intermediate_owner_is_replaced() {
    let shell = SlotOwnerShell::new();
    let first = shell.document();
    let control = elwindui::new!(SlotOwnerBound(shell: Rc::clone(&shell)));
    assert_eq!(control.width(), Some(10.0));

    first.set_width(20.0);
    assert_eq!(control.width(), Some(20.0), "the nested owner is observed");

    let second = SlotOwnerDocument::new();
    second.set_width(30.0);
    shell.set_document(Rc::clone(&second));
    assert_eq!(control.width(), Some(30.0), "the replacement owner is read");

    first.set_width(99.0);
    assert_eq!(
        control.width(),
        Some(30.0),
        "the replaced owner no longer reaches the Control"
    );
    second.set_width(40.0);
    assert_eq!(
        control.width(),
        Some(40.0),
        "the replacement owner is observed"
    );

    drop(control);
    assert_eq!(
        Rc::strong_count(&first),
        1,
        "no subscription keeps the old owner alive"
    );
}

#[elwindui::store]
mod slot_owner_store {
    pub struct SlotOwnerStore {
        #[observable(default = true)]
        focusable: bool,
    }
}

#[elwindui::component(inherits ContentControl)]
struct SlotStoreBase {
    body: view! {
        tab_stop: SlotOwnerStore::instance().focusable
    },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "store base" } }),
}

#[elwindui::component]
impl SlotStoreBase {}

#[elwindui::component(inherits crate::SlotStoreBase)]
struct SlotStoreDerived {
    body: view! {
        on_got_focus: || { ORDER.with(|order| order.borrow_mut().push("store derived")) }
    },

    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "store derived",
        }
    }),
}

#[elwindui::component]
impl SlotStoreDerived {}

#[test]
fn a_base_level_control_setting_follows_its_owner_in_a_derived_control() {
    let store = SlotOwnerStore::instance();
    store.set_focusable(true);
    let control = SlotStoreDerived::new();
    assert!(control.is_tab_stop());
    store.set_focusable(false);
    assert!(
        !control.is_tab_stop(),
        "the base level's `body:` setting re-syncs inside a derived Control"
    );
    store.set_focusable(true);
    assert!(control.is_tab_stop());

    control.unmount();
    store.set_focusable(false);
    assert!(control.is_tab_stop(), "no base-level update after unmount");
    store.set_focusable(true);
}

#[test]
fn a_control_setting_stops_following_its_owner_after_unmount() {
    let shell = SlotOwnerShell::new();
    let control = elwindui::new!(SlotOwnerBound(shell: Rc::clone(&shell)));
    control.unmount();
    shell.set_focusable(false);
    assert!(control.is_tab_stop(), "no update after unmount");
    let weak = Rc::downgrade(&control);
    drop(control);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        Rc::strong_count(&shell),
        1,
        "no subscription keeps the owner"
    );
}

// A generated chain over a hand-written (class-backed) ancestor: the generated leaf's `TypeInfo`
// cannot resolve the ancestor's `value` (two-way) nor `UIElement`'s `width`, so both are
// inherited unresolved. A use-site binding to either still gets its initial value, each later
// OneWay value and, for `value`, the two-way write-back.

#[elwindui::component(inherits elwindui::core::ui::Control)]
#[prop(two_way, value: f32)]
pub struct RawValueControl {
    value: Cell<f32>,
    on_value_change: RefCell<Option<Box<dyn Fn(f32)>>>,
}

#[elwindui::component]
impl RawValueControl {
    fn set_value(&self, value: f32) {
        self.value.set(value);
    }

    #[inherent]
    pub fn set_on_value_change(&self, callback: Box<dyn Fn(f32)>) {
        *self.on_value_change.borrow_mut() = Some(callback);
    }

    #[inherent]
    pub fn current_value(&self) -> f32 {
        self.value.get()
    }

    /// A user edit: stores the value and reports it.
    #[inherent]
    pub fn user_edit(&self, value: f32) {
        self.value.set(value);
        if let Some(callback) = self.on_value_change.borrow().as_ref() {
            callback(value);
        }
    }

    fn construct() -> Self {
        Self {
            base: elwindui::core::ui::Control::construct(),
            value: Cell::new(0.0),
            on_value_change: RefCell::new(None),
        }
    }
}

#[elwindui::component(inherits crate::RawValueControl)]
struct GeneratedValueLeaf {
    body: view! {
        tab_stop: true
    },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "value leaf" } }),
}

#[elwindui::component]
impl GeneratedValueLeaf {}

#[elwindui::component(inherits VerticalLayout)]
struct UnresolvedBindingHost {
    #[prop(default = 2.0)]
    amount: f32,
    #[prop(default = 40.0)]
    leaf_width: f32,

    body: view! {
        #[id("leaf")]
        let leaf = GeneratedValueLeaf {
            value <=> amount
            width: leaf_width
        };

        leaf
    },
}

#[elwindui::component]
impl UnresolvedBindingHost {}

#[test]
fn inherited_unresolved_properties_follow_one_way_and_two_way_bindings() {
    let host = UnresolvedBindingHost::new();
    let leaf = host.leaf();
    assert_eq!(leaf.base.current_value(), 2.0, "initial inherited value");
    assert_eq!(
        leaf.width(),
        Some(40.0),
        "initial inherited UIElement value"
    );

    host.set_amount(3.0);
    assert_eq!(
        leaf.base.current_value(),
        3.0,
        "OneWay update of an inherited property"
    );
    host.set_leaf_width(55.0);
    assert_eq!(
        leaf.width(),
        Some(55.0),
        "OneWay update of an inherited UIElement property"
    );

    leaf.base.user_edit(7.0);
    assert_eq!(
        host.amount(),
        7.0,
        "two-way write-back through the inherited property"
    );
}

// The same over a generated chain whose `TypeInfo` resolves at the use site (`PlainBase` over the
// builtin `VerticalLayout`): `width`/`tab_stop` are `UIElement`'s, inherited unresolved.
#[elwindui::component(inherits VerticalLayout)]
struct ResolvedChainHost {
    #[prop(default = 21.0)]
    plain_width: f32,
    #[prop(default = false)]
    plain_tab_stop: bool,

    body: view! {
        #[id("plain")]
        let plain = PlainBase { width: plain_width, tab_stop: plain_tab_stop };

        plain
    },
}

#[elwindui::component]
impl ResolvedChainHost {}

#[test]
fn an_inherited_unresolved_property_on_a_resolved_chain_follows_one_way_bindings() {
    let host = ResolvedChainHost::new();
    let plain = host.plain();
    assert_eq!(plain.width(), Some(21.0));
    assert!(!plain.is_tab_stop());
    host.set_plain_width(34.0);
    host.set_plain_tab_stop(true);
    assert_eq!(
        plain.width(),
        Some(34.0),
        "OneWay update of an inherited property"
    );
    assert!(plain.is_tab_stop());
}
