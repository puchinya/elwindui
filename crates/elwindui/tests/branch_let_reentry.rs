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
