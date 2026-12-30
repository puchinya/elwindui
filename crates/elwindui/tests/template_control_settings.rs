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
    // One declaration, for the target OS's own backend, however many backend features are enabled.
    let shortcuts = control.declared_shortcuts();
    assert!(
        shortcuts.len() == 1 && shortcuts[0].event_name == "on_toggle",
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

// Issue #362 (F2-R): the same inherited-unresolved `value` bound from a `for` item. The item
// template element resolves to a generated component, but `value` is declared only by its
// class-backed ancestor, so both the item observer and the two-way write-back go through the
// declaring class's props macro.

#[elwindui::viewmodel]
mod value_row {
    pub struct ValueRow {
        #[observable(default = 3.0f32)]
        amount: f32,
    }
}

#[elwindui::viewmodel]
mod value_rows {
    use super::ValueRow;

    pub struct ValueRows {
        #[observable(default = Vec::new())]
        rows: Vec<ValueRow>,
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct InheritedForHost {
    #[bindable]
    vm: Rc<ValueRows>,

    body: view! {
        for row in vm.rows {
            GeneratedValueLeaf { value <=> row.amount }
        }
    },
}

#[elwindui::component]
impl InheritedForHost {}

#[test]
fn an_inherited_unresolved_two_way_property_in_a_for_item_round_trips() {
    let row = ValueRow::new();
    let rows = ValueRows::new();
    rows.rows_push(row.clone());
    let host = elwindui::new!(InheritedForHost(vm: rows.clone()));
    let children = host.visual_children();
    let leaf = children[0]
        .as_any()
        .downcast_ref::<GeneratedValueLeaf>()
        .expect("the item template builds the generated leaf");

    assert_eq!(
        leaf.base.current_value(),
        3.0,
        "initial value from the item"
    );
    row.set_amount(5.0);
    assert_eq!(
        leaf.base.current_value(),
        5.0,
        "item change reaches the widget"
    );
    leaf.base.user_edit(8.0);
    assert_eq!(
        row.amount(),
        8.0,
        "a widget edit writes back to the same item"
    );
    assert_eq!(rows.rows()[0].amount(), 8.0);
}

// Issue #362 (F1-R): a Control's `body:` setting that reads an `#[environment(..)]` field takes
// the value of the Environment it is mounted with (not the key's default), follows later changes
// at every composed level, and stops after unmount. A semantic brush resolves at mount, against
// the effective (scoped) Environment, and follows theme changes.

#[elwindui::environment_key(name = slot_env_focusable, value = bool, default = true)]
pub struct SlotEnvFocusable;

#[elwindui::component(inherits ContentControl)]
struct SlotEnvBase {
    #[environment(slot_env_focusable)]
    can_focus: bool,

    body: view! { tab_stop: can_focus },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "env base" } }),
}

#[elwindui::component]
impl SlotEnvBase {}

#[elwindui::component(inherits crate::SlotEnvBase)]
struct SlotEnvDerived {
    body: view! { width: 7.0 },

    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "env derived",
        }
    }),
}

#[elwindui::component]
impl SlotEnvDerived {}

#[elwindui::component(inherits VerticalLayout)]
struct SlotEnvScopeHost {
    body: view! {
        EnvironmentScope {
            slot_env_focusable: false,
            SlotEnvBase {}
            SlotEnvDerived {}
        }
    },
}

#[elwindui::component]
impl SlotEnvScopeHost {}

#[test]
fn an_environment_control_setting_takes_the_mounted_override_not_the_default() {
    let host = SlotEnvScopeHost::new();
    let children = host.visual_children();
    assert_eq!(children.len(), 2);
    assert!(
        !children[0].is_tab_stop(),
        "the scoped `false` wins over the key's default `true`"
    );
    assert!(
        !children[1].is_tab_stop(),
        "a base-level setting of a derived Control too"
    );
    assert_eq!(children[1].width(), Some(7.0));
}

#[elwindui::environment_key(name = slot_env_live_focusable, value = bool, default = true)]
pub struct SlotEnvLiveFocusable;

#[elwindui::component(inherits ContentControl)]
struct SlotEnvLiveBase {
    #[environment(slot_env_live_focusable)]
    can_focus: bool,

    body: view! { tab_stop: can_focus },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "live base" } }),
}

#[elwindui::component]
impl SlotEnvLiveBase {}

#[elwindui::component(inherits crate::SlotEnvLiveBase)]
struct SlotEnvLiveDerived {
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "live derived",
        }
    }),
}

#[elwindui::component]
impl SlotEnvLiveDerived {}

#[test]
fn an_environment_control_setting_follows_later_changes_until_unmount() {
    let environment = elwindui::core::environment::application_environment();
    environment.set::<SlotEnvLiveFocusable>(true);
    let base = SlotEnvLiveBase::new();
    let derived = SlotEnvLiveDerived::new();
    assert!(base.is_tab_stop() && derived.is_tab_stop());

    environment.set::<SlotEnvLiveFocusable>(false);
    assert!(!base.is_tab_stop(), "a later change reaches the Control");
    assert!(
        !derived.is_tab_stop(),
        "and the base-level setting of a derived Control"
    );

    base.unmount();
    derived.unmount();
    environment.set::<SlotEnvLiveFocusable>(true);
    assert!(
        !base.is_tab_stop() && !derived.is_tab_stop(),
        "an unmounted Control no longer follows the Environment"
    );
}

#[elwindui::component(inherits elwindui::core::ui::Control)]
#[prop(semantic_brush, accent: Option<elwindui::core::graphics::Brush>)]
pub struct RawAccentControl {
    accent: RefCell<Option<elwindui::core::graphics::Brush>>,
}

#[elwindui::component]
impl RawAccentControl {
    fn set_accent(&self, value: Option<elwindui::core::graphics::Brush>) {
        *self.accent.borrow_mut() = value;
    }

    fn clear_accent(&self) {
        *self.accent.borrow_mut() = None;
    }

    #[inherent]
    pub fn current_accent(&self) -> Option<elwindui::core::graphics::Brush> {
        self.accent.borrow().clone()
    }

    fn construct() -> Self {
        Self {
            base: elwindui::core::ui::Control::construct(),
            accent: RefCell::new(None),
        }
    }
}

#[elwindui::component(inherits crate::RawAccentControl)]
struct GeneratedAccentLeaf {
    body: view! { accent: elwindui::core::theme::BrushStyle::Primary },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "accent" } }),
}

#[elwindui::component]
impl GeneratedAccentLeaf {}

#[elwindui::component(inherits crate::GeneratedAccentLeaf)]
struct DerivedAccentLeaf {
    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "derived accent",
        }
    }),
}

#[elwindui::component]
impl DerivedAccentLeaf {}

fn solid(r: u8, g: u8, b: u8) -> elwindui::core::graphics::Brush {
    elwindui::core::graphics::Brush::Solid(elwindui::core::graphics::Color::rgb(r, g, b))
}

#[elwindui::component(inherits VerticalLayout)]
struct AccentScopeHost {
    #[prop(default = elwindui::core::theme::BrushStyle::Value(solid(4, 5, 6)))]
    scoped_primary: elwindui::core::theme::BrushStyle,

    body: view! {
        EnvironmentScope {
            primary: scoped_primary,
            GeneratedAccentLeaf {}
        }
    },
}

#[elwindui::component]
impl AccentScopeHost {}

#[test]
fn an_inherited_semantic_brush_setting_resolves_at_mount_and_follows_theme_changes() {
    use elwindui::core::theme::BrushStyle;
    let environment = elwindui::core::environment::application_environment();
    environment
        .set::<elwindui::core::theme::PrimaryBrushEnvironment>(BrushStyle::Value(solid(1, 2, 3)));

    // Constructed but not mounted: nothing is resolved yet, and nothing panics.
    let unmounted = GeneratedAccentLeaf::__new_unmounted();
    assert_eq!(unmounted.base.current_accent(), None);
    unmounted.mount(environment.clone());
    assert_eq!(unmounted.base.current_accent(), Some(solid(1, 2, 3)));

    environment
        .set::<elwindui::core::theme::PrimaryBrushEnvironment>(BrushStyle::Value(solid(7, 8, 9)));
    assert_eq!(
        unmounted.base.current_accent(),
        Some(solid(7, 8, 9)),
        "a later theme change reaches the Control"
    );

    let derived = DerivedAccentLeaf::new();
    assert_eq!(
        derived.base.base.current_accent(),
        Some(solid(7, 8, 9)),
        "a base-level brush setting of a derived Control resolves at mount"
    );
    environment
        .set::<elwindui::core::theme::PrimaryBrushEnvironment>(BrushStyle::Value(solid(2, 4, 6)));
    assert_eq!(derived.base.base.current_accent(), Some(solid(2, 4, 6)));
    assert_eq!(unmounted.base.current_accent(), Some(solid(2, 4, 6)));

    let host = AccentScopeHost::new();
    let leaf = host.visual_children()[0].clone();
    let leaf = leaf
        .as_any()
        .downcast_ref::<GeneratedAccentLeaf>()
        .expect("the scope builds the generated leaf");
    assert_eq!(
        leaf.base.current_accent(),
        Some(solid(4, 5, 6)),
        "resolved against the effective scoped Environment"
    );
}

// Issue #362 (F1-R, re-review 3): the Control itself applies its mount-resolved Environment
// value, with no wrapping parent resync to rely on.
#[test]
fn an_environment_control_setting_is_applied_by_a_direct_mount() {
    let scoped = elwindui::core::environment::application_environment().derive();
    scoped.set::<SlotEnvFocusable>(false);

    let base = SlotEnvBase::__new_unmounted();
    assert!(base.is_tab_stop(), "the key's default before mount");
    base.mount(scoped.clone());
    assert!(!base.can_focus(), "the field takes the mounted value");
    assert!(!base.is_tab_stop(), "and the Control applies it at mount");

    let derived = SlotEnvDerived::__new_unmounted();
    assert!(derived.is_tab_stop());
    SlotEnvDerivedExt::mount(&*derived, scoped.clone());
    assert!(
        !derived.is_tab_stop(),
        "a base-level setting of a derived Control is applied at mount too"
    );
    assert_eq!(derived.width(), Some(7.0));

    scoped.set::<SlotEnvFocusable>(true);
    assert!(base.is_tab_stop() && derived.is_tab_stop());

    base.unmount();
    derived.unmount();
    scoped.set::<SlotEnvFocusable>(false);
    assert!(
        base.is_tab_stop() && derived.is_tab_stop(),
        "an unmounted Control no longer follows the Environment"
    );
}

// Issue #362 (F1-R, re-review 3): a theme change refreshes only brush-dependent settings; a
// field-bound setting keeps its use-site override until its own field changes.
#[elwindui::component(inherits crate::RawAccentControl)]
struct ThemedFocusLeaf {
    #[prop(default = true)]
    focusable: bool,

    body: view! {
        accent: elwindui::core::theme::BrushStyle::Primary
        tab_stop: focusable
    },

    template: template_view!(|templated_parent: Self| { TextBlock { text: "themed" } }),
}

#[elwindui::component]
impl ThemedFocusLeaf {}

#[elwindui::component(inherits VerticalLayout)]
struct ThemedFocusUseSite {
    body: view! {
        #[id("leaf")]
        let leaf = ThemedFocusLeaf { tab_stop: false };

        leaf
    },
}

#[elwindui::component]
impl ThemedFocusUseSite {}

#[test]
fn a_theme_change_refreshes_brushes_without_replaying_use_site_overridden_settings() {
    use elwindui::core::theme::{BrushStyle, PrimaryBrushEnvironment};
    let environment = elwindui::core::environment::application_environment();
    environment.set::<PrimaryBrushEnvironment>(BrushStyle::Value(solid(1, 1, 1)));

    let page = ThemedFocusUseSite::new();
    let leaf = page.leaf();
    assert!(
        !leaf.is_tab_stop(),
        "the use-site value wins at construction"
    );
    assert_eq!(leaf.base.current_accent(), Some(solid(1, 1, 1)));

    environment.set::<PrimaryBrushEnvironment>(BrushStyle::Value(solid(2, 2, 2)));
    assert_eq!(
        leaf.base.current_accent(),
        Some(solid(2, 2, 2)),
        "the theme change reaches the brush"
    );
    assert!(
        !leaf.is_tab_stop(),
        "but does not replay the field-bound setting the use site overrode"
    );

    leaf.set_focusable(false);
    leaf.set_focusable(true);
    assert!(
        leaf.is_tab_stop(),
        "only a change of its own field re-applies it"
    );
}

// Issue #362 (F1-R, re-review 3): a reactive brush inherited through a resolved generated base
// whose declaring ancestor is class-backed is still recognised as a brush: never resolved before
// mount, resolved against the mounted scope, and following its field and the theme.
#[elwindui::component(inherits crate::GeneratedAccentLeaf)]
struct ReactiveAccentLeaf {
    #[prop(default = elwindui::core::theme::BrushStyle::Primary)]
    tone: elwindui::core::theme::BrushStyle,

    body: view! { accent: tone },

    template: template_view!(|templated_parent: Self| {
        TextBlock {
            text: "reactive accent",
        }
    }),
}

#[elwindui::component]
impl ReactiveAccentLeaf {}

#[test]
fn a_reactive_inherited_brush_through_a_partially_resolved_chain_resolves_at_mount() {
    use elwindui::core::theme::{BrushStyle, PrimaryBrushEnvironment};
    let scoped = elwindui::core::environment::application_environment().derive();
    scoped.set::<PrimaryBrushEnvironment>(BrushStyle::Value(solid(3, 3, 3)));

    let leaf = ReactiveAccentLeaf::__new_unmounted();
    assert_eq!(
        leaf.base.base.current_accent(),
        None,
        "nothing before mount"
    );
    ReactiveAccentLeafExt::mount(&*leaf, scoped.clone());
    assert_eq!(
        leaf.base.base.current_accent(),
        Some(solid(3, 3, 3)),
        "resolved against the mounted scope"
    );

    scoped.set::<PrimaryBrushEnvironment>(BrushStyle::Value(solid(5, 5, 5)));
    assert_eq!(leaf.base.base.current_accent(), Some(solid(5, 5, 5)));

    leaf.set_tone(BrushStyle::Value(solid(9, 9, 9)));
    assert_eq!(leaf.base.base.current_accent(), Some(solid(9, 9, 9)));
}
