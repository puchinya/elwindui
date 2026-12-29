//! Issue #425: an event handler written on an element of a `for` row uses the row's item, and the
//! items of enclosing `for`s, as plain Rust values.
//! `elwindui-custom-controls/tests/for_row_component_state.rs` covers rows built on demand.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::rc::Rc;

use elwindui::core::base::{Point, Size};
use elwindui::core::input::{KeyModifiers, RoutedEventArgs, TappedEventArgs};
use elwindui::core::ui::{TextBlock, UIElementExt, layout_root};

fn blocks(node: &Rc<dyn UIElementExt>, out: &mut Vec<Rc<dyn UIElementExt>>) {
    if node.as_any().downcast_ref::<TextBlock>().is_some() {
        out.push(Rc::clone(node));
    }
    for child in node.visual_children() {
        blocks(&child, out);
    }
}

/// Taps the `index`th text of the view.
fn tap(view: &Rc<impl UIElementExt>, index: usize) {
    let mut found = Vec::new();
    blocks(&(view.clone() as Rc<dyn UIElementExt>), &mut found);
    tap_element(&found[index]);
}

fn tap_element(element: &Rc<dyn UIElementExt>) {
    elwindui::core::ui::dispatch_routed(
        element,
        "on_tapped",
        &TappedEventArgs {
            position: Point { x: 7.0, y: 0.0 },
            modifiers: KeyModifiers::default(),
        },
        &RoutedEventArgs::default(),
    );
}

#[elwindui::viewmodel]
mod item_model {
    pub struct Item {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = 0)]
        taps: i32,
        #[observable(default = Vec::new())]
        subs: Vec<std::rc::Rc<crate::Item>>,
    }
}

fn item(name: &str) -> Rc<Item> {
    let item = Item::new();
    item.set_name(name.to_string());
    item
}

/// Raises events that are not routed, with and without an argument.
#[elwindui::component(inherits VerticalLayout)]
struct Source {
    on_pick: fn(i32),
    on_done: fn(),
    #[state(default = None)]
    pick: Option<Rc<dyn Fn(i32)>>,
    #[state(default = None)]
    done: Option<Rc<dyn Fn()>>,
    body: view! { TextBlock { text: "source" } },
}

#[elwindui::component]
impl Source {}

impl Source {
    pub fn set_on_pick(&self, callback: Box<dyn Fn(i32)>) {
        self.set_pick(Some(Rc::from(callback)));
    }
    pub fn set_on_done(&self, callback: Box<dyn Fn()>) {
        self.set_done(Some(Rc::from(callback)));
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct Rows {
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = Vec::new())]
    names: Vec<String>,
    #[state(default = String::new())]
    log: String,
    body: view! {
        for it in items {
            TextBlock { text: it.name on_tapped: |_event| { log = it.name(); } }
            TextBlock { text: it.name on_tapped: |_event| it.set_taps(it.taps() + 1) }
        }
        for name in names {
            TextBlock { text: name on_tapped: |_event| { log = format!("{name}!"); } }
        }
    },
}

#[elwindui::component]
impl Rows {}

#[test]
fn a_handler_uses_the_item_of_its_row() {
    let view = Rows::new();
    let (a, b) = (item("a"), item("b"));
    view.set_items(vec![Rc::clone(&a), Rc::clone(&b)]);
    view.set_names(vec!["x".to_string(), "y".to_string()]);
    tap(&view, 2);
    assert_eq!(view.log(), "b");
    tap(&view, 3);
    tap(&view, 3);
    assert_eq!((a.taps(), b.taps()), (0, 2));
    a.set_name("A".to_string());
    tap(&view, 0);
    assert_eq!(view.log(), "A", "the handler sees the same instance");
    tap(&view, 5);
    assert_eq!(view.log(), "y!");
}

#[test]
fn a_removed_row_and_a_dropped_view_release_the_items_of_their_handlers() {
    let view = Rows::new();
    let (a, b) = (item("a"), item("b"));
    view.set_items(vec![Rc::clone(&a), Rc::clone(&b)]);
    view.set_items(vec![Rc::clone(&a)]);
    assert_eq!(Rc::strong_count(&b), 1);
    let weak = Rc::downgrade(&view);
    drop(view);
    assert!(weak.upgrade().is_none());
    assert_eq!(Rc::strong_count(&a), 1);
}

#[elwindui::component(inherits VerticalLayout)]
struct NestedRows {
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[state(default = String::new())]
    log: String,
    body: view! {
        for it in items {
            VerticalLayout {
                for sub in it.subs {
                    TextBlock {
                        text: sub.name
                        on_tapped: |_event| { log = format!("{}/{}", it.name(), sub.name()); }
                    }
                }
                for it in it.subs {
                    TextBlock { text: it.name on_tapped: |_event| { log = it.name(); } }
                }
            }
        }
    },
}

#[elwindui::component]
impl NestedRows {}

#[test]
fn a_nested_handler_uses_outer_and_inner_items() {
    let view = NestedRows::new();
    let a = item("a");
    a.set_subs(vec![item("x"), item("y")]);
    view.set_items(vec![a]);
    tap(&view, 1);
    assert_eq!(view.log(), "a/y");
    tap(&view, 2);
    assert_eq!(view.log(), "x", "the inner item hides the outer one");
}

#[elwindui::component(inherits VerticalLayout)]
struct ShadowRows {
    #[prop(default = vec![item("item")])]
    items: Vec<Rc<Item>>,
    #[prop(default = String::from("field"))]
    entry: String,
    #[state(default = String::new())]
    log: String,
    body: view! {
        for entry in items {
            TextBlock { text: entry.name on_tapped: |_event| { log = entry.name(); } }
            TextBlock { text: entry.name on_tapped: |entry| { log = entry.position.x.to_string(); } }
        }
        TextBlock { text: entry on_tapped: |_event| { log = entry.clone(); } }
    },
}

#[elwindui::component]
impl ShadowRows {}

#[test]
fn a_parameter_wins_over_the_item_and_the_item_over_a_field() {
    let view = ShadowRows::new();
    tap(&view, 0);
    assert_eq!(view.log(), "item");
    tap(&view, 1);
    assert_eq!(view.log(), "7");
    tap(&view, 2);
    assert_eq!(view.log(), "field");
}

#[elwindui::component(inherits VerticalLayout)]
struct CallbackRows {
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[state(default = String::new())]
    log: String,
    body: view! {
        for it in items {
            Source {
                on_pick: |index| { log = format!("{}{index}", it.name()); }
                on_done: || { log = it.name(); }
            }
        }
    },
}

#[elwindui::component]
impl CallbackRows {}

#[test]
fn callback_fields_with_and_without_arguments_use_the_item() {
    let view = CallbackRows::new();
    view.set_items(vec![item("a")]);
    let row = view.visual_children().remove(0);
    let source = row.as_any().downcast_ref::<Source>().expect("a Source row");
    source.pick().expect("wired")(3);
    assert_eq!(view.log(), "a3");
    source.done().expect("wired")();
    assert_eq!(view.log(), "a");
}

#[elwindui::component(inherits Control)]
struct TemplatedRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    template: template_view!(|this: Self| {
        VerticalLayout {
            for it in this.items {
                TextBlock { text: it.name on_tapped: |_event| { it.set_taps(it.taps() + 1); } }
            }
        }
    }),
}

#[elwindui::component]
impl TemplatedRows {}

#[test]
fn a_template_row_handler_uses_the_item() {
    let view = TemplatedRows::new();
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    tap(&view, 0);
    assert_eq!(view.items()[0].taps(), 1);
    let item = view.items().remove(0);
    elwindui::core::ui::unmount_subtree(&root);
    drop((view, root));
    assert_eq!(Rc::strong_count(&item), 1);
}

#[elwindui::component(inherits VerticalLayout)]
struct PopupRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    body: view! {
        TextBlock {
            text: "target"
            context_popup: view! {
                VerticalLayout {
                    for it in items {
                        TextBlock { text: it.name on_tapped: |_event| { it.set_taps(it.taps() + 1); } }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl PopupRows {}

#[test]
fn a_deferred_view_row_handler_uses_the_item() {
    let view = PopupRows::new();
    let target = view.visual_children().remove(0);
    let popup = target
        .context_popup()
        .expect("a popup")
        .build(elwindui::core::ui::ViewBuildContext {
            owner: Rc::downgrade(&target),
            environment: elwindui::core::environment::application_environment(),
        })
        .expect("the popup is built");
    let mut rows = Vec::new();
    blocks(&popup, &mut rows);
    tap_element(&rows[0]);
    assert_eq!(view.items()[0].taps(), 1);
}

/// Handlers of a template's own elements use the wiring its rows use: several of them can name the
/// templated parent, and none of them keeps it.
#[elwindui::component(inherits Control)]
struct TemplatedHandlers {
    #[prop(default = 0)]
    count: i32,
    template: template_view!(|this: Self| {
        VerticalLayout {
            TextBlock { text: "up" on_tapped: |_event| { this.set_count(this.count() + 1); } }
            TextBlock { text: "down" on_tapped: |_event| { this.set_count(this.count() - 1); } }
        }
    }),
}

#[elwindui::component]
impl TemplatedHandlers {}

#[test]
fn template_handlers_share_the_templated_parent_without_keeping_it() {
    let view = TemplatedHandlers::new();
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    tap(&view, 0);
    tap(&view, 0);
    tap(&view, 1);
    assert_eq!(view.count(), 1);
    let weak = Rc::downgrade(&view);
    elwindui::core::ui::unmount_subtree(&root);
    drop((view, root));
    assert!(
        weak.upgrade().is_none(),
        "a handler kept the templated parent"
    );
}
