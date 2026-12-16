//! Issue #360: leaving and re-entering an `if` / `if let` / `match` branch
//! (`docs/specs/dsl_spec.md` §5).
//!
//! - A view `let` element placed in a branch belongs to the view, not to the branch: leaving the
//!   branch detaches it without unmounting it, and re-entering places the same instance again.
//!   It is unmounted only together with its owning component.
//! - Every other element of a branch is discarded when the branch is left and built afresh when
//!   it is selected again — including nested regions, a single-content (`ContentControl`) slot,
//!   a branch inside an `EnvironmentScope` (mounted against the scope) and one in a ControlTemplate.
//! - An inline element of a lazily built branch (at any depth) reads the component's own
//!   `#[prop]`, a `#[bindable]` owner path and the branch's `if let` binding, and follows their
//!   changes — also when the regions sit directly in the view root rather than in one root
//!   element.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use elwindui::core::ui::UIElementExt;

thread_local! {
    static CARD_UNMOUNTS: Cell<u32> = const { Cell::new(0) };
    static FRESH_MOUNTS: Cell<u32> = const { Cell::new(0) };
    static NESTED_MOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::viewmodel]
mod reentry_models {
    pub struct ReentryDoc {
        #[observable(default = String::new())]
        title: String,
    }
}

#[elwindui::viewmodel]
mod reentry_shell_model {
    pub struct ReentryShell {
        #[observable(default = None)]
        selected: Option<std::rc::Rc<crate::ReentryDoc>>,
        #[observable(default = String::from("shell"))]
        name: String,
    }
}

/// A view `let` element that records its own unmount.
#[elwindui::component(inherits VerticalLayout)]
struct ReentryCard {
    body: view! {
        on_unmount {
            CARD_UNMOUNTS.with(|count| count.set(count.get() + 1));
        }
        TextBlock { text: "card" }
    },
}

#[elwindui::component]
impl ReentryCard {}

/// An ordinary (non-`let`) branch element that counts how often it is built.
#[elwindui::component(inherits VerticalLayout)]
struct FreshLeaf {
    body: view! {
        on_mount {
            FRESH_MOUNTS.with(|count| count.set(count.get() + 1));
        }
        TextBlock { text: "fresh" }
    },
}

#[elwindui::component]
impl FreshLeaf {}

/// A nested region's element that counts how often it is built.
#[elwindui::component(inherits VerticalLayout)]
struct NestedLeaf {
    body: view! {
        on_mount {
            NESTED_MOUNTS.with(|count| count.set(count.get() + 1));
        }
        TextBlock { text: "nested" }
    },
}

#[elwindui::component]
impl NestedLeaf {}

/// The Issue's reproduction (its regions placed directly in the view root), plus a nested region
/// and a single-content slot.
#[elwindui::component(inherits VerticalLayout)]
struct ReentryView {
    #[bindable]
    shell: Rc<ReentryShell>,
    #[prop(default = true)]
    mounted: bool,
    #[prop(default = true)]
    inner: bool,

    body: view! {
        #[id("bound")]
        let bound = TextBlock { text: "bound" };
        #[id("plain")]
        let plain = ReentryCard { };

        if let Some(doc) = shell.selected {
            VerticalLayout { bound }
        } else {
            TextBlock { text: "none" }
        }
        if mounted {
            VerticalLayout { plain FreshLeaf { } }
        }
        if mounted {
            if inner {
                NestedLeaf { }
            }
        }
        ContentControl {
            if mounted {
                VerticalLayout { TextBlock { text: "scalar" } }
            } else {
                TextBlock { text: "off" }
            }
        }
    },
}

#[elwindui::component]
impl ReentryView {}

/// Inline elements of lazily built branches reading own fields and the branch binding.
#[elwindui::component(inherits VerticalLayout)]
struct InlineReferences {
    #[bindable]
    shell: Rc<ReentryShell>,
    #[prop(default = true)]
    open: bool,
    #[prop(default = String::from("label"))]
    label: String,

    body: view! {
        if let Some(chosen) = shell.selected {
            HorizontalLayout {
                TextBlock { text: chosen.title }
                VerticalLayout { TextBlock { text: shell.name } }
            }
        }
        if open {
            TextBlock { text: label }
            VerticalLayout { TextBlock { text: shell.name } }
        }
    },
}

#[elwindui::component]
impl InlineReferences {}

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    fn walk(element: &Rc<dyn UIElementExt>, out: &mut Vec<String>) {
        if let Some(label) = element
            .accessibility_semantics()
            .and_then(|semantics| semantics.label)
        {
            out.push(label);
        }
        for child in element.visual_children() {
            walk(&child, out);
        }
    }
    let mut out = Vec::new();
    walk(element, &mut out);
    out
}

fn doc(title: &str) -> Rc<ReentryDoc> {
    let doc = ReentryDoc::new();
    doc.set_title(title.to_string());
    doc
}

fn as_element<T: UIElementExt + 'static>(element: &Rc<T>) -> Rc<dyn UIElementExt> {
    Rc::clone(element) as Rc<dyn UIElementExt>
}

fn same(left: &Rc<dyn UIElementExt>, right: &Rc<dyn UIElementExt>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(left), Rc::as_ptr(right))
}

fn reset() {
    CARD_UNMOUNTS.with(|count| count.set(0));
    FRESH_MOUNTS.with(|count| count.set(0));
    NESTED_MOUNTS.with(|count| count.set(0));
}

#[test]
fn let_elements_are_placed_again_when_their_branch_is_reentered() {
    reset();
    let shell = ReentryShell::new();
    shell.set_selected(Some(doc("a")));
    let view = elwindui::new!(ReentryView(shell: Rc::clone(&shell)));
    let bound = as_element(&view.bound());
    let plain = as_element(&view.plain());
    let first_bound_host = bound
        .visual_parent()
        .expect("`bound` is placed in its branch");
    let first_plain_host = plain
        .visual_parent()
        .expect("`plain` is placed in its branch");
    assert_eq!(first_bound_host.visual_children().len(), 1);
    assert_eq!(first_plain_host.visual_children().len(), 2);

    shell.set_selected(None);
    view.set_mounted(false);
    assert!(
        bound.visual_parent().is_none(),
        "a left branch releases its `let` element"
    );
    assert!(
        plain.visual_parent().is_none(),
        "a left branch releases its `let` element"
    );
    assert!(
        bound.parent().is_none() && plain.parent().is_none(),
        "a released `let` element keeps no logical parent either"
    );
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        0,
        "a `let` element is not unmounted while its owner lives"
    );

    shell.set_selected(Some(doc("b")));
    view.set_mounted(true);
    let bound_host = bound.visual_parent().expect("`bound` is placed again");
    let plain_host = plain.visual_parent().expect("`plain` is placed again");
    assert!(
        !same(&bound_host, &first_bound_host),
        "the branch host itself is rebuilt"
    );
    assert!(
        !same(&plain_host, &first_plain_host),
        "the branch host itself is rebuilt"
    );
    assert_eq!(bound_host.visual_children().len(), 1);
    assert_eq!(plain_host.visual_children().len(), 2);
    assert!(same(&bound_host.visual_children()[0], &bound));
    assert!(same(&plain_host.visual_children()[0], &plain));
    assert!(
        same(&as_element(&view.bound()), &bound) && same(&as_element(&view.plain()), &plain),
        "the `#[id]` accessors keep returning the same instances"
    );
    assert_eq!(CARD_UNMOUNTS.with(Cell::get), 0);

    view.unmount();
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        1,
        "unmounting the owner unmounts its `let` element exactly once"
    );
}

#[test]
fn let_element_detached_at_owner_unmount_is_still_unmounted() {
    reset();
    let shell = ReentryShell::new();
    let view = elwindui::new!(ReentryView(shell: Rc::clone(&shell)));
    view.set_mounted(false);
    assert!(view.plain().visual_parent().is_none());

    view.unmount();
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        1,
        "a `let` element outside its branch is unmounted with its owner"
    );
}

#[test]
fn other_branch_elements_are_rebuilt_on_reentry() {
    reset();
    let shell = ReentryShell::new();
    let view = elwindui::new!(ReentryView(shell: Rc::clone(&shell)));
    let root = as_element(&view);
    assert_eq!(FRESH_MOUNTS.with(Cell::get), 1);
    assert_eq!(NESTED_MOUNTS.with(Cell::get), 1);
    let first_host = view.plain().visual_parent().expect("`plain` is placed");
    let first_texts = texts(&root);
    assert!(first_texts.contains(&"nested".to_string()));
    assert!(first_texts.contains(&"scalar".to_string()));

    view.set_mounted(false);
    let off_texts = texts(&root);
    assert!(off_texts.contains(&"off".to_string()));
    assert!(!off_texts.contains(&"nested".to_string()));
    assert!(!off_texts.contains(&"scalar".to_string()));

    view.set_mounted(true);
    assert_eq!(
        FRESH_MOUNTS.with(Cell::get),
        2,
        "a re-selected branch builds its ordinary elements afresh"
    );
    assert!(
        !same(
            &view.plain().visual_parent().expect("placed again"),
            &first_host
        ),
        "the left branch's host is not reused"
    );
    let on_texts = texts(&root);
    assert!(
        on_texts.contains(&"nested".to_string()),
        "a nested region is shown again"
    );
    assert_eq!(
        NESTED_MOUNTS.with(Cell::get),
        2,
        "a nested region inside a re-selected branch is built afresh too"
    );
    assert!(
        on_texts.contains(&"scalar".to_string()),
        "a single-content slot is filled again"
    );
    assert!(!on_texts.contains(&"off".to_string()));

    view.set_inner(false);
    view.set_inner(true);
    assert!(texts(&root).contains(&"nested".to_string()));
    assert_eq!(NESTED_MOUNTS.with(Cell::get), 3);
}

#[test]
fn inline_branch_elements_read_own_fields_and_bindings() {
    let shell = ReentryShell::new();
    let chosen = doc("first");
    shell.set_selected(Some(Rc::clone(&chosen)));
    let view = elwindui::new!(InlineReferences(shell: Rc::clone(&shell)));
    let root = as_element(&view);
    assert_eq!(texts(&root), ["first", "shell", "label", "shell"]);

    shell.set_name("renamed".to_string());
    view.set_label("relabeled".to_string());
    chosen.set_title("second".to_string());
    assert_eq!(texts(&root), ["second", "renamed", "relabeled", "renamed"]);

    shell.set_selected(None);
    view.set_open(false);
    assert!(texts(&root).is_empty());

    shell.set_name("again".to_string());
    shell.set_selected(Some(doc("third")));
    view.set_open(true);
    assert_eq!(texts(&root), ["third", "again", "relabeled", "again"]);
}

// ---------------------------------------------------------------------------
// A branch inside an `EnvironmentScope` and inside a ControlTemplate is built afresh too.
// ---------------------------------------------------------------------------

thread_local! {
    static SCOPED_MOUNTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static TEMPLATE_MOUNTS: Cell<u32> = const { Cell::new(0) };
}

#[elwindui::environment_key(
    name = reentry_scope_locale,
    value = String,
    default = String::from("root")
)]
pub struct ReentryScopeLocale;

#[elwindui::component(inherits VerticalLayout)]
struct ScopedLeaf {
    #[environment(reentry_scope_locale)]
    locale: String,

    body: view! {
        on_mount {
            SCOPED_MOUNTS.with(|mounts| mounts.borrow_mut().push(self.locale()));
        }
        TextBlock { text: locale }
    },
}

#[elwindui::component]
impl ScopedLeaf {}

#[elwindui::component(inherits VerticalLayout)]
struct ScopedBranchView {
    #[prop(default = true)]
    show: bool,

    body: view! {
        EnvironmentScope {
            reentry_scope_locale: "scoped",
            if show {
                ScopedLeaf { }
            }
        }
    },
}

#[elwindui::component]
impl ScopedBranchView {}

#[elwindui::component(inherits VerticalLayout)]
struct TemplateLeaf {
    body: view! {
        on_mount {
            TEMPLATE_MOUNTS.with(|count| count.set(count.get() + 1));
        }
        TextBlock { text: "templated" }
    },
}

#[elwindui::component]
impl TemplateLeaf {}

#[elwindui::component(inherits ContentControl)]
struct TemplateBranchView {
    #[prop(default = true)]
    show: bool,

    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            if show {
                TemplateLeaf { }
            }
        }
    }),
}

#[elwindui::component]
impl TemplateBranchView {}

#[test]
fn a_branch_inside_an_environment_scope_is_rebuilt_against_the_scope() {
    SCOPED_MOUNTS.with(|mounts| mounts.borrow_mut().clear());
    let view = ScopedBranchView::new();
    assert_eq!(
        SCOPED_MOUNTS.with(|mounts| mounts.borrow().clone()),
        ["scoped"]
    );

    view.set_show(false);
    view.set_show(true);
    assert_eq!(
        SCOPED_MOUNTS.with(|mounts| mounts.borrow().clone()),
        ["scoped", "scoped"],
        "a re-selected branch inside a scope is built afresh and mounts against the scope"
    );
    assert_eq!(texts(&as_element(&view)), ["scoped"]);
}

#[test]
fn a_branch_inside_a_control_template_is_rebuilt_on_reentry() {
    TEMPLATE_MOUNTS.with(|count| count.set(0));
    let view = TemplateBranchView::new();
    assert!(view.apply_template());
    assert_eq!(TEMPLATE_MOUNTS.with(Cell::get), 1);

    view.set_show(false);
    assert!(texts(&as_element(&view)).is_empty());
    view.set_show(true);
    assert_eq!(
        TEMPLATE_MOUNTS.with(Cell::get),
        2,
        "a re-selected branch of a ControlTemplate is built afresh"
    );
    assert_eq!(texts(&as_element(&view)), ["templated"]);
}

// ---------------------------------------------------------------------------
// Review of PR #374: inline elements are branch-owned whatever their siblings are, a nested
// scalar region inside a left branch is rebuilt, and a ControlTemplate's `let` element belongs to
// the template.
// ---------------------------------------------------------------------------

/// The element whose own visual children show `label` (e.g. the `FreshLeaf` holding "fresh").
fn holder(element: &Rc<dyn UIElementExt>, label: &str) -> Option<Rc<dyn UIElementExt>> {
    for child in element.visual_children() {
        let shows_label = child
            .accessibility_semantics()
            .and_then(|semantics| semantics.label)
            .is_some_and(|text| text == label);
        if shows_label {
            return Some(Rc::clone(element));
        }
        if let Some(found) = holder(&child, label) {
            return Some(found);
        }
    }
    None
}

fn fresh_mounts() -> u32 {
    FRESH_MOUNTS.with(Cell::get)
}

fn nested_mounts() -> u32 {
    NESTED_MOUNTS.with(Cell::get)
}

/// Branches whose inline elements sit next to a `let` reference and a nested region (no wrapping
/// element), for both `if` and `match`.
#[elwindui::component(inherits VerticalLayout)]
struct MixedBranchView {
    #[prop(default = false)]
    show: bool,
    #[prop(default = 0)]
    pick: u8,
    #[prop(default = true)]
    inner: bool,

    body: view! {
        #[id("mixcard")]
        let mixcard = ReentryCard { };

        if show {
            mixcard
            FreshLeaf { }
            if inner {
                NestedLeaf { }
            }
        }
        match pick {
            1 => {
                FreshLeaf { }
                if inner {
                    NestedLeaf { }
                }
            }
            _ => {
                TextBlock { text: "other" }
            }
        }
    },
}

#[elwindui::component]
impl MixedBranchView {}

#[test]
fn inline_elements_next_to_a_let_reference_and_a_nested_region_are_rebuilt() {
    reset();
    let view = elwindui::new!(MixedBranchView());
    let root = as_element(&view);
    let card = as_element(&view.mixcard());
    assert_eq!(fresh_mounts(), 0, "an unselected branch builds nothing");
    assert_eq!(nested_mounts(), 0);
    assert!(card.visual_parent().is_none());

    view.set_show(true);
    assert_eq!((fresh_mounts(), nested_mounts()), (1, 1));
    let first_fresh = holder(&root, "fresh").expect("FreshLeaf is shown");
    let first_nested = holder(&root, "nested").expect("NestedLeaf is shown");
    assert!(same(&card.visual_parent().expect("placed"), &root));
    assert_eq!(texts(&root), ["card", "fresh", "nested", "other"]);

    view.set_show(false);
    assert!(card.visual_parent().is_none());
    assert_eq!(CARD_UNMOUNTS.with(Cell::get), 0);
    assert_eq!(texts(&root), ["other"]);

    view.set_show(true);
    assert_eq!(
        (fresh_mounts(), nested_mounts()),
        (2, 2),
        "the inline element and the nested region are built afresh"
    );
    let fresh = holder(&root, "fresh").expect("FreshLeaf is shown again");
    let nested = holder(&root, "nested").expect("NestedLeaf is shown again");
    assert!(
        !same(&fresh, &first_fresh),
        "a retired inline element is not reused"
    );
    assert!(
        !same(&nested, &first_nested),
        "a retired nested element is not reused"
    );
    assert!(
        same(&card, &as_element(&view.mixcard())) && card.visual_parent().is_some(),
        "the `let` element is the same instance, placed again"
    );
    assert_eq!(texts(&root), ["card", "fresh", "nested", "other"]);

    view.unmount();
    assert_eq!(CARD_UNMOUNTS.with(Cell::get), 1);
}

#[test]
fn match_arm_inline_elements_next_to_a_nested_region_are_rebuilt() {
    reset();
    let view = elwindui::new!(MixedBranchView());
    let root = as_element(&view);
    assert_eq!(texts(&root), ["other"]);
    assert_eq!((fresh_mounts(), nested_mounts()), (0, 0));

    view.set_pick(1);
    assert_eq!((fresh_mounts(), nested_mounts()), (1, 1));
    let first_fresh = holder(&root, "fresh").expect("FreshLeaf is shown");
    let first_nested = holder(&root, "nested").expect("NestedLeaf is shown");

    view.set_pick(0);
    assert_eq!(texts(&root), ["other"]);
    view.set_pick(1);
    assert_eq!((fresh_mounts(), nested_mounts()), (2, 2));
    assert!(!same(&holder(&root, "fresh").expect("shown"), &first_fresh));
    assert!(!same(
        &holder(&root, "nested").expect("shown"),
        &first_nested
    ));
    assert_eq!(texts(&root), ["fresh", "nested"]);
}

/// A nested region in a single-content slot, its inner selector unchanged while the outer one
/// leaves and re-enters.
#[elwindui::component(inherits VerticalLayout)]
struct NestedScalarView {
    #[prop(default = true)]
    outer: bool,
    #[prop(default = 1)]
    pick: u8,
    #[prop(default = true)]
    inner: bool,

    body: view! {
        ContentControl {
            if outer {
                if inner {
                    FreshLeaf { }
                } else {
                    TextBlock { text: "inner off" }
                }
            } else {
                TextBlock { text: "off" }
            }
        }
        ContentControl {
            match pick {
                1 => {
                    if inner {
                        NestedLeaf { }
                    } else {
                        TextBlock { text: "inner off" }
                    }
                }
                _ => {
                    TextBlock { text: "other" }
                }
            }
        }
    },
}

#[elwindui::component]
impl NestedScalarView {}

#[test]
fn a_nested_scalar_region_is_rebuilt_when_its_outer_branch_is_reentered() {
    reset();
    let view = elwindui::new!(NestedScalarView());
    let root = as_element(&view);
    assert_eq!(texts(&root), ["fresh", "nested"]);
    let first_fresh = holder(&root, "fresh").expect("FreshLeaf is shown");
    let first_nested = holder(&root, "nested").expect("NestedLeaf is shown");
    assert_eq!((fresh_mounts(), nested_mounts()), (1, 1));

    view.set_outer(false);
    view.set_pick(0);
    assert_eq!(texts(&root), ["off", "other"]);

    view.set_outer(true);
    view.set_pick(1);
    assert_eq!(texts(&root), ["fresh", "nested"]);
    assert_eq!(
        (fresh_mounts(), nested_mounts()),
        (2, 2),
        "the inner branch is built afresh although its own selector did not change"
    );
    assert!(!same(&holder(&root, "fresh").expect("shown"), &first_fresh));
    assert!(!same(
        &holder(&root, "nested").expect("shown"),
        &first_nested
    ));
}

/// A ControlTemplate `let` element placed in a branch of the template.
#[elwindui::component(inherits ContentControl)]
struct TemplateLetView {
    #[prop(default = true)]
    show: bool,
    #[prop(default = String::from("label"))]
    label: String,

    template: template_view!(|templated_parent: Self| {
        let card = ReentryCard { };
        let caption = TextBlock { text: templated_parent.label };
        VerticalLayout {
            if show {
                card
                VerticalLayout { caption }
            }
        }
    }),
}

#[elwindui::component]
impl TemplateLetView {}

#[test]
fn a_control_template_let_element_belongs_to_the_template() {
    reset();
    let view = TemplateLetView::new();
    assert!(view.apply_template());
    let root = as_element(&view);
    assert_eq!(texts(&root), ["card", "label"]);
    let card = holder(&root, "card").expect("the template's card is shown");
    let caption_host = holder(&root, "label").expect("the caption is shown");
    let caption = Rc::clone(&caption_host.visual_children()[0]);
    let card_host = card.visual_parent().expect("placed in the branch");

    view.set_show(false);
    assert!(texts(&root).is_empty());
    assert!(card.visual_parent().is_none() && card.parent().is_none());
    assert!(caption.visual_parent().is_none() && caption.parent().is_none());
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        0,
        "leaving the branch does not unmount the template's `let` element"
    );

    view.set_label("relabeled".to_string());
    view.set_show(true);
    assert_eq!(
        texts(&root),
        ["card", "relabeled"],
        "the retained `let` element keeps following the templated parent"
    );
    let card_again = holder(&root, "card").expect("shown again");
    assert!(
        same(&card_again, &card),
        "the same `let` instance is placed again"
    );
    assert!(same(
        &holder(&root, "relabeled").expect("shown").visual_children()[0],
        &caption
    ));
    assert!(same(
        &card.visual_parent().expect("placed again"),
        &card_host
    ));
    assert_eq!(CARD_UNMOUNTS.with(Cell::get), 0);

    view.set_show(false);
    view.unmount();
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        1,
        "the template's `let` element is unmounted once with the templated control"
    );
}

/// A `let` element that is a single-content slot's whole branch.
#[elwindui::component(inherits VerticalLayout)]
struct ScalarLetView {
    #[prop(default = true)]
    show: bool,

    body: view! {
        let slotcard = ReentryCard { };
        ContentControl {
            if show {
                slotcard
            } else {
                TextBlock { text: "off" }
            }
        }
    },
}

#[elwindui::component]
impl ScalarLetView {}

#[test]
fn a_let_element_in_a_single_content_slot_is_detached_and_placed_again() {
    reset();
    let view = elwindui::new!(ScalarLetView());
    let root = as_element(&view);
    let card = holder(&root, "card").expect("the card fills the slot");
    let slot = card.visual_parent().expect("placed in the slot");

    view.set_show(false);
    assert_eq!(texts(&root), ["off"]);
    assert!(card.visual_parent().is_none() && card.parent().is_none());
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        0,
        "replacing the content only detaches it"
    );

    view.set_show(true);
    assert_eq!(texts(&root), ["card"]);
    assert!(same(&holder(&root, "card").expect("shown"), &card));
    assert!(same(&card.visual_parent().expect("placed again"), &slot));

    view.set_show(false);
    view.unmount();
    assert_eq!(CARD_UNMOUNTS.with(Cell::get), 1);
}

/// A single-content slot hosting a region below the view root, with no attribute of its own.
#[elwindui::component(inherits VerticalLayout)]
struct DeepSlotView {
    #[prop(default = true)]
    outer: bool,

    body: view! {
        VerticalLayout {
            spacing: 2.0
            ContentControl {
                if outer {
                    FreshLeaf { }
                } else {
                    TextBlock { text: "off" }
                }
            }
        }
    },
}

#[elwindui::component]
impl DeepSlotView {}

#[test]
fn a_slot_below_the_view_root_is_refreshed_and_rebuilt() {
    reset();
    let view = elwindui::new!(DeepSlotView());
    let root = as_element(&view);
    let first = holder(&root, "fresh").expect("shown");
    view.set_outer(false);
    assert_eq!(texts(&root), ["off"]);
    view.set_outer(true);
    assert_eq!(texts(&root), ["fresh"]);
    assert_eq!(fresh_mounts(), 2);
    assert!(!same(&holder(&root, "fresh").expect("shown again"), &first));
}

/// A branch placing a `let` element next to an inline element of the same type.
#[elwindui::component(inherits VerticalLayout)]
struct SameTypeBranchView {
    #[prop(default = true)]
    show: bool,

    body: view! {
        let pinned = TextBlock { text: "pinned" };
        VerticalLayout {
            if show {
                pinned
                TextBlock { text: "inline" }
            }
        }
    },
}

#[elwindui::component]
impl SameTypeBranchView {}

#[test]
fn a_let_element_next_to_an_inline_element_of_the_same_type_keeps_both() {
    let view = elwindui::new!(SameTypeBranchView());
    let root = as_element(&view);
    assert_eq!(texts(&root), ["pinned", "inline"]);
    let pinned = labelled(&root, "pinned").expect("shown");
    let inline = labelled(&root, "inline").expect("shown");
    view.set_show(false);
    assert!(texts(&root).is_empty());
    view.set_show(true);
    assert_eq!(texts(&root), ["pinned", "inline"]);
    assert!(same(
        &labelled(&root, "pinned").expect("shown again"),
        &pinned
    ));
    assert!(!same(
        &labelled(&root, "inline").expect("shown again"),
        &inline
    ));
}

/// The element itself that shows `label`.
fn labelled(element: &Rc<dyn UIElementExt>, label: &str) -> Option<Rc<dyn UIElementExt>> {
    let shows_label = element
        .accessibility_semantics()
        .and_then(|semantics| semantics.label)
        .is_some_and(|text| text == label);
    if shows_label {
        return Some(Rc::clone(element));
    }
    element
        .visual_children()
        .iter()
        .find_map(|child| labelled(child, label))
}

/// A ControlTemplate whose root itself is a region: an inline card in one branch, the
/// template's `let` card in another.
#[elwindui::component(inherits ContentControl)]
struct TemplateRootRegionView {
    #[prop(default = 0)]
    pick: u8,

    // Written in the brace-less arm form rustfmt leaves in this macro body (`0 => Card {},`,
    // `1 => pinned,`): the DSL accepts both.
    template: template_view!(|templated_parent: Self| {
        let pinned = ReentryCard {};
        match pick {
            0 => ReentryCard {},
            1 => pinned,
            _ => TextBlock { text: "off" },
        }
    }),
}

#[elwindui::component]
impl TemplateRootRegionView {}

#[test]
fn a_replaced_template_root_is_unmounted_unless_it_is_a_template_let() {
    reset();
    let view = TemplateRootRegionView::new();
    let pick = |n: u8| view.set_pick(n);
    assert!(view.apply_template());
    let root = as_element(&view);
    assert_eq!(texts(&root), ["card"]);

    pick(2);
    assert_eq!(texts(&root), ["off"]);
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        1,
        "the replaced inline root is unmounted"
    );

    pick(1);
    let pinned = holder(&root, "card").expect("the let card is the root");
    pick(2);
    pick(1);
    assert!(same(&holder(&root, "card").expect("shown again"), &pinned));
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        1,
        "a template `let` root is only detached when it is replaced"
    );

    pick(2);
    view.unmount();
    assert_eq!(
        CARD_UNMOUNTS.with(Cell::get),
        2,
        "the template's `let` root is unmounted once with the templated control"
    );
}

// ---------------------------------------------------------------------------
// Re-review of PR #374: an `EnvironmentScope` inside a lazily built branch — nested below an
// inline element or placed directly in the branch — is derived once per live branch instance,
// before the elements inside it, follows a dynamic override in place while the branch is live, and
// is derived afresh when the branch is selected again. Ordinary views and ControlTemplates alike.
// ---------------------------------------------------------------------------

#[elwindui::viewmodel]
mod scope_rows {
    pub struct ScopeRow {
        #[observable(default = String::new())]
        name: String,
    }
}

fn scoped_mounts() -> Vec<String> {
    SCOPED_MOUNTS.with(|mounts| mounts.borrow().clone())
}

fn clear_scoped_mounts() {
    SCOPED_MOUNTS.with(|mounts| mounts.borrow_mut().clear());
}

#[elwindui::component(inherits VerticalLayout)]
struct LazyScopeView {
    #[prop(default = false)]
    show: bool,
    #[prop(default = false)]
    deep: bool,
    #[prop(default = String::from("outer"))]
    outer: String,
    #[prop(default = String::from("inner"))]
    inner: String,
    #[prop(default = Vec::new())]
    rows: Vec<Rc<ScopeRow>>,

    body: view! {
        if show {
            VerticalLayout {
                EnvironmentScope {
                    reentry_scope_locale: outer,
                    ScopedLeaf { }
                    EnvironmentScope {
                        reentry_scope_locale: inner,
                        ScopedLeaf { }
                        if deep {
                            ScopedLeaf { }
                        }
                    }
                    for row in rows {
                        ScopedLeaf { }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl LazyScopeView {}

#[elwindui::component(inherits VerticalLayout)]
struct DirectScopeView {
    #[prop(default = false)]
    show: bool,
    #[prop(default = String::from("direct"))]
    locale: String,

    body: view! {
        if show {
            EnvironmentScope {
                reentry_scope_locale: locale,
                ScopedLeaf { }
                ScopedLeaf { }
            }
        } else {
            TextBlock { text: "none" }
        }
    },
}

#[elwindui::component]
impl DirectScopeView {}

#[elwindui::component(inherits ContentControl)]
struct TemplateScopeView {
    #[prop(default = false)]
    show: bool,
    #[prop(default = String::from("templated"))]
    locale: String,

    template: template_view!(|templated_parent: Self| {
        VerticalLayout {
            if show {
                VerticalLayout {
                    EnvironmentScope {
                        reentry_scope_locale: locale,
                        ScopedLeaf { }
                    }
                }
                EnvironmentScope {
                    reentry_scope_locale: "template direct",
                    ScopedLeaf { }
                }
            }
        }
    }),
}

#[elwindui::component]
impl TemplateScopeView {}

#[test]
fn a_scope_nested_in_a_lazy_branch_is_derived_per_branch_instance() {
    clear_scoped_mounts();
    let view = LazyScopeView::new();
    assert!(
        scoped_mounts().is_empty(),
        "an unselected branch builds nothing"
    );
    assert!(texts(&as_element(&view)).is_empty());

    view.set_show(true);
    assert_eq!(scoped_mounts(), ["outer", "inner"]);
    assert_eq!(texts(&as_element(&view)), ["outer", "inner"]);

    // A region inside the inner scope, and a `for` inside the outer one, mount against the live
    // branch instance's scopes.
    view.set_deep(true);
    let row = ScopeRow::new();
    view.set_rows(vec![row.clone(), ScopeRow::new()]);
    assert_eq!(
        scoped_mounts(),
        ["outer", "inner", "inner", "outer", "outer"]
    );
    assert_eq!(
        texts(&as_element(&view)),
        ["outer", "inner", "inner", "outer", "outer"]
    );

    // A dynamic override follows in place: nothing is rebuilt, the nested scope sees the new
    // outer value only where it does not override it.
    clear_scoped_mounts();
    view.set_outer("outer 2".to_string());
    view.set_inner("inner 2".to_string());
    assert!(
        scoped_mounts().is_empty(),
        "an override change rebuilds nothing"
    );
    assert_eq!(
        texts(&as_element(&view)),
        ["outer 2", "inner 2", "inner 2", "outer 2", "outer 2"]
    );

    // Leaving drops the scopes with the branch; re-entering derives them afresh from the current
    // values.
    view.set_show(false);
    assert!(texts(&as_element(&view)).is_empty());
    view.set_outer("outer 3".to_string());
    view.set_show(true);
    assert_eq!(
        scoped_mounts(),
        ["outer 3", "inner 2", "inner 2", "outer 3", "outer 3"]
    );
    assert_eq!(
        texts(&as_element(&view)),
        ["outer 3", "inner 2", "inner 2", "outer 3", "outer 3"]
    );
}

#[test]
fn a_scope_placed_directly_in_a_branch_is_transparent() {
    clear_scoped_mounts();
    let view = DirectScopeView::new();
    assert_eq!(texts(&as_element(&view)), ["none"]);
    assert!(scoped_mounts().is_empty());

    view.set_show(true);
    assert_eq!(scoped_mounts(), ["direct", "direct"]);
    // No element stands for the scope: its children are the view's own children.
    assert_eq!(view.visual_children().len(), 2);
    assert_eq!(texts(&as_element(&view)), ["direct", "direct"]);

    view.set_locale("changed".to_string());
    assert_eq!(texts(&as_element(&view)), ["changed", "changed"]);
    assert_eq!(
        scoped_mounts().len(),
        2,
        "an override change rebuilds nothing"
    );

    view.set_show(false);
    assert_eq!(texts(&as_element(&view)), ["none"]);
    view.set_show(true);
    assert_eq!(
        scoped_mounts(),
        ["direct", "direct", "changed", "changed"],
        "a re-selected branch derives its scope afresh"
    );
    assert_eq!(texts(&as_element(&view)), ["changed", "changed"]);
}

#[test]
fn a_scope_in_a_lazy_control_template_branch_is_derived_per_branch_instance() {
    clear_scoped_mounts();
    let view = TemplateScopeView::new();
    assert!(view.apply_template());
    assert!(scoped_mounts().is_empty());

    view.set_show(true);
    assert_eq!(scoped_mounts(), ["templated", "template direct"]);
    assert_eq!(texts(&as_element(&view)), ["templated", "template direct"]);

    view.set_locale("retemplated".to_string());
    assert_eq!(
        texts(&as_element(&view)),
        ["retemplated", "template direct"]
    );
    assert_eq!(
        scoped_mounts().len(),
        2,
        "an override change rebuilds nothing"
    );

    view.set_show(false);
    assert!(texts(&as_element(&view)).is_empty());
    view.set_show(true);
    assert_eq!(
        scoped_mounts(),
        [
            "templated",
            "template direct",
            "retemplated",
            "template direct"
        ]
    );
    assert_eq!(
        texts(&as_element(&view)),
        ["retemplated", "template direct"]
    );
}
