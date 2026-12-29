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

#[elwindui::component(inherits VerticalLayout)]
struct MacroRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[state(default = String::new())]
    log: String,
    body: view! {
        for it in items {
            TextBlock {
                text: it.name
                on_tapped: |_event| {
                    let it = it.name();
                    assert_eq!(it, "a");
                    log = it;
                }
            }
            TextBlock { text: it.name on_tapped: |_event| { assert!(it.taps() == 0); it.set_taps(1); } }
        }
    },
}

#[elwindui::component]
impl MacroRows {}

#[test]
fn a_handler_reads_the_item_before_a_local_hides_it_and_inside_a_macro() {
    let view = MacroRows::new();
    tap(&view, 0);
    assert_eq!(view.log(), "a");
    tap(&view, 1);
    assert_eq!(view.items()[0].taps(), 1);
}

/// Everything a template instance can hold: handlers, rows, an owner path and a hook, with a root
/// whose own attributes are refreshed.
#[elwindui::component(inherits Control)]
struct OwnedTemplate {
    #[prop(default = Vec::new())]
    items: Vec<Rc<Item>>,
    #[prop(default = None)]
    current: Option<Rc<Item>>,
    #[prop(default = 1.0)]
    gap: f32,
    template: template_view!(|this: Self| {
        on_mount { this.set_gap(2.0); }
        VerticalLayout {
            spacing: this.gap
            for it in this.items {
                TextBlock { text: it.name on_tapped: |_event| { it.set_taps(it.taps() + 1); } }
            }
            if let Some(shown) = this.current {
                TextBlock { text: shown.name on_tapped: |_event| { this.set_gap(3.0); } }
            }
        }
    }),
}

#[elwindui::component]
impl OwnedTemplate {}

fn build_popup(target: &Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
    target
        .context_popup()
        .expect("a popup")
        .build(elwindui::core::ui::ViewBuildContext {
            owner: Rc::downgrade(target),
            environment: elwindui::core::environment::application_environment(),
        })
        .expect("the popup is built")
}

/// Dropping a view releases it and its items even if it was never unmounted.
#[test]
fn a_dropped_template_is_released_without_an_unmount() {
    let a = item("a");
    let view = OwnedTemplate::new();
    view.set_items(vec![Rc::clone(&a)]);
    view.set_current(Some(Rc::clone(&a)));
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    tap(&view, 0);
    tap(&view, 1);
    assert_eq!((a.taps(), view.gap()), (1, 3.0));
    let weak = Rc::downgrade(&view);
    drop((view, root));
    assert!(weak.upgrade().is_none(), "the template kept its parent");
    assert_eq!(Rc::strong_count(&a), 1);
}

#[test]
fn a_dropped_standalone_template_and_its_popup_are_released_without_an_unmount() {
    let template: elwindui::core::ui::ControlTemplate<OwnedTemplate> = elwindui::template_view!(|this: OwnedTemplate| {
        VerticalLayout {
            spacing: this.gap
            TextBlock {
                text: "target"
                on_tapped: |_event| { this.set_gap(5.0); }
                context_popup: view! {
                    VerticalLayout {
                        spacing: this.gap
                        for it in this.items {
                            TextBlock {
                                text: it.name
                                on_tapped: |_event| { it.set_taps(it.taps() + 1); }
                            }
                        }
                    }
                }
            }
        }
    });
    let a = item("a");
    let view = OwnedTemplate::__new_unmounted();
    view.set_items(vec![Rc::clone(&a)]);
    let root = template.__build(elwindui::core::ui::ControlTemplateContext {
        control: view.clone(),
        environment: elwindui::core::environment::application_environment(),
    });
    let target = root.visual_children().remove(0);
    let popup = build_popup(&target);
    let mut rows = Vec::new();
    blocks(&popup, &mut rows);
    tap_element(&rows[0]);
    assert_eq!(a.taps(), 1);
    view.set_items(vec![Rc::clone(&a), item("b")]);
    rows.clear();
    blocks(&popup, &mut rows);
    assert_eq!(rows.len(), 2, "the popup follows the parent");
    rows.clear();

    let weak_popup = Rc::downgrade(&popup);
    drop(popup);
    assert!(weak_popup.upgrade().is_none(), "the popup kept itself");
    tap_element(&target);
    assert_eq!(view.gap(), 5.0);
    let (weak_root, weak_view) = (Rc::downgrade(&root), Rc::downgrade(&view));
    drop((target, root, view));
    assert!(weak_root.upgrade().is_none());
    assert!(weak_view.upgrade().is_none());
    assert_eq!(Rc::strong_count(&a), 1);
}

#[test]
fn a_dropped_popup_of_a_component_is_released_without_an_unmount() {
    let view = PopupRows::new();
    let item = view.items().remove(0);
    let target = view.visual_children().remove(0);
    let popup = build_popup(&target);
    let (weak_popup, weak_view) = (Rc::downgrade(&popup), Rc::downgrade(&view));
    drop((popup, target));
    assert!(weak_popup.upgrade().is_none());
    drop(view);
    assert!(weak_view.upgrade().is_none());
    assert_eq!(Rc::strong_count(&item), 1);
}

/// A root placed by a `let` is reachable under two names.
#[test]
fn a_dropped_popup_whose_root_is_a_let_is_released_without_an_unmount() {
    let template: elwindui::core::ui::ControlTemplate<OwnedTemplate> = elwindui::template_view!(|this: OwnedTemplate| {
        let frame = VerticalLayout {
            min_width: this.gap
            TextBlock {
                text: "target"
                context_popup: view! {
                    let panel = VerticalLayout {
                        min_width: this.gap
                        for it in this.items {
                            TextBlock {
                                text: it.name
                                on_tapped: |_event| { it.set_taps(it.taps() + 1); }
                            }
                        }
                    };
                    panel
                }
            }
        };
        frame
    });
    let min_width = |element: &Rc<dyn UIElementExt>| element.min_width();
    let a = item("a");
    let view = OwnedTemplate::__new_unmounted();
    view.set_items(vec![Rc::clone(&a)]);
    let root = template.__build(elwindui::core::ui::ControlTemplateContext {
        control: view.clone(),
        environment: elwindui::core::environment::application_environment(),
    });
    let target = root.visual_children().remove(0);
    let popup = build_popup(&target);
    view.set_gap(6.0);
    view.set_items(vec![item("b"), Rc::clone(&a)]);
    assert_eq!(
        (min_width(&root), min_width(&popup)),
        (Some(6.0), Some(6.0))
    );
    tap_element(&popup.visual_children()[1]);
    assert_eq!(a.taps(), 1);

    let weak_popup = Rc::downgrade(&popup);
    drop(popup);
    assert!(weak_popup.upgrade().is_none(), "the popup kept itself");
    view.set_gap(7.0);
    assert_eq!(
        min_width(&root),
        Some(7.0),
        "the template still follows its parent"
    );
    let (weak_root, weak_view) = (Rc::downgrade(&root), Rc::downgrade(&view));
    drop((target, root));
    assert!(weak_root.upgrade().is_none(), "the root kept itself");
    drop(view);
    assert!(weak_view.upgrade().is_none());
    assert_eq!(Rc::strong_count(&a), 1);
}

/// Generated wiring calls the component `this`; an item may have the same name.
#[elwindui::component(inherits VerticalLayout)]
struct ThisRows {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = vec!["s".to_string()])]
    names: Vec<String>,
    #[prop(default = String::from("!"))]
    suffix: String,
    #[state(default = String::new())]
    log: String,
    body: view! {
        for this in items {
            TextBlock {
                text: format!("{}{suffix}", this.name)
                on_tapped: |_event| { log = format!("{}{}", this.name(), suffix); }
            }
            Source {
                on_pick: |index| { log = format!("{}{index}{}", this.name(), suffix); }
                on_done: || { log = this.name(); }
            }
        }
        for this in names {
            TextBlock { text: this on_tapped: |_event| { log = format!("{this}{}", suffix); } }
        }
        TextBlock {
            text: "target"
            context_popup: view! {
                VerticalLayout {
                    for this in items {
                        TextBlock {
                            text: this.name
                            on_tapped: |_event| { log = format!("popup {}{}", this.name(), suffix); }
                        }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl ThisRows {}

#[elwindui::component(inherits Control)]
struct ThisTemplate {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = String::from("!"))]
    suffix: String,
    template: template_view!(|parent: Self| {
        VerticalLayout {
            for this in parent.items {
                TextBlock {
                    text: format!("{}{}", this.name, parent.suffix)
                    on_tapped: |_event| { parent.set_suffix(this.name()); }
                }
            }
        }
    }),
}

#[elwindui::component]
impl ThisTemplate {}

#[test]
fn an_item_may_be_called_like_the_generated_owner() {
    let view = ThisRows::new();
    tap(&view, 0);
    assert_eq!(view.log(), "a!");
    let source = view.visual_children().remove(1);
    let source = source.as_any().downcast_ref::<Source>().expect("a Source");
    source.pick().expect("wired")(3);
    assert_eq!(view.log(), "a3!");
    source.done().expect("wired")();
    assert_eq!(view.log(), "a");
    tap(&view, 2);
    assert_eq!(view.log(), "s!");
    let popup = build_popup(&view.visual_children()[3]);
    let mut rows = Vec::new();
    blocks(&popup, &mut rows);
    tap_element(&rows[0]);
    assert_eq!(view.log(), "popup a!");
    view.set_suffix("?".to_string());
    let mut found = Vec::new();
    blocks(&(view.clone() as Rc<dyn UIElementExt>), &mut found);
    let first = found[0].as_any().downcast_ref::<TextBlock>().expect("text");
    assert_eq!(first.text.borrow().as_str(), "a?");
    view.items()[0].set_name("c".to_string());
    assert_eq!(first.text.borrow().as_str(), "c?");

    let view = ThisTemplate::new();
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    let mut found = Vec::new();
    blocks(&root, &mut found);
    let text = found[0].as_any().downcast_ref::<TextBlock>().expect("text");
    view.set_suffix("?".to_string());
    assert_eq!(text.text.borrow().as_str(), "a?");
    view.items()[0].set_name("c".to_string());
    assert_eq!(text.text.borrow().as_str(), "c?");
    tap(&view, 0);
    assert_eq!(view.suffix(), "c");
}

impl Item {
    pub fn bump(&self) {
        self.set_taps(self.taps() + 1);
    }
}

/// Declares a routed event without arguments.
#[elwindui::component(inherits VerticalLayout)]
struct RoutedSource {
    #[routed]
    on_fire: fn(),
    body: view! { TextBlock { text: "routed" } },
}

#[elwindui::component]
impl RoutedSource {}

#[elwindui::component(inherits VerticalLayout)]
struct RoutedRows {
    #[prop(default = vec![item("a"), item("b")])]
    items: Vec<Rc<Item>>,
    body: view! {
        for it in items {
            RoutedSource { on_fire: it.bump }
            RoutedSource { on_fire: || it.bump }
        }
    },
}

#[elwindui::component]
impl RoutedRows {}

#[test]
fn a_routed_event_given_as_a_value_or_a_closure_uses_the_item() {
    let view = RoutedRows::new();
    let fire = |index: usize| {
        elwindui::core::ui::dispatch_routed(
            &view.visual_children()[index],
            "on_fire",
            &(),
            &RoutedEventArgs::default(),
        );
    };
    let taps = || (view.items()[0].taps(), view.items()[1].taps());
    fire(2);
    assert_eq!(taps(), (0, 1));
    fire(3);
    assert_eq!(taps(), (0, 2));
}

/// A handler's parameter and a local in its body may be called `this` too.
#[elwindui::component(inherits VerticalLayout)]
struct ThisHandlers {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = String::from("!"))]
    suffix: String,
    #[state(default = String::new())]
    log: String,
    body: view! {
        for it in items {
            TextBlock {
                text: it.name
                on_tapped: |this| {
                    log = format!("{}:{}{}", it.name(), this.position.x, suffix);
                    suffix = "?".to_string();
                }
            }
            TextBlock {
                text: it.name
                on_tapped: |event| {
                    let this = format!("{}/{}", it.name(), event.position.x);
                    log = format!("{this}{}", suffix);
                    suffix = this;
                }
            }
            Source {
                on_pick: |this| { log = format!("{}{this}{}", it.name(), suffix); }
                on_done: || { let this = it.name(); log = this; }
            }
            RoutedSource { on_fire: || { let this = it.name(); suffix = format!("{this}."); } }
        }
        TextBlock {
            text: "target"
            context_popup: view! {
                VerticalLayout {
                    for it in items {
                        TextBlock {
                            text: it.name
                            on_tapped: |this| {
                                log = format!("popup {}:{}{}", it.name(), this.position.x, suffix);
                            }
                        }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl ThisHandlers {}

#[elwindui::component(inherits Control)]
struct ThisHandlersTemplate {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = String::from("!"))]
    suffix: String,
    template: template_view!(|parent: Self| {
        VerticalLayout {
            for it in parent.items {
                TextBlock {
                    text: it.name
                    on_tapped: |this| {
                        parent.set_suffix(format!("{}:{}{}", it.name(), this.position.x, parent.suffix()));
                    }
                }
                TextBlock {
                    text: it.name
                    on_tapped: |_event| { let this = it.name(); parent.set_suffix(this); }
                }
            }
        }
    }),
}

#[elwindui::component]
impl ThisHandlersTemplate {}

#[test]
fn a_parameter_and_a_local_may_be_called_like_the_generated_owner() {
    let view = ThisHandlers::new();
    tap(&view, 0);
    assert_eq!((view.log(), view.suffix()), ("a:7!".into(), "?".into()));
    tap(&view, 1);
    assert_eq!((view.log(), view.suffix()), ("a/7?".into(), "a/7".into()));
    let source = view.visual_children().remove(2);
    let source = source.as_any().downcast_ref::<Source>().expect("a Source");
    source.pick().expect("wired")(3);
    assert_eq!(view.log(), "a3a/7");
    source.done().expect("wired")();
    assert_eq!(view.log(), "a");
    elwindui::core::ui::dispatch_routed(
        &view.visual_children()[3],
        "on_fire",
        &(),
        &RoutedEventArgs::default(),
    );
    assert_eq!(view.suffix(), "a.");
    let popup = build_popup(&view.visual_children()[4]);
    let mut rows = Vec::new();
    blocks(&popup, &mut rows);
    tap_element(&rows[0]);
    assert_eq!(view.log(), "popup a:7a.");

    let view = ThisHandlersTemplate::new();
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    tap(&view, 0);
    assert_eq!(view.suffix(), "a:7!");
    tap(&view, 1);
    assert_eq!(view.suffix(), "a");
}

/// Outside a `for` the same names are free, and `this` is the component where nothing hides it.
#[elwindui::component(inherits VerticalLayout)]
struct ThisElsewhere {
    #[prop(default = vec![item("a")])]
    items: Vec<Rc<Item>>,
    #[prop(default = String::from("!"))]
    suffix: String,
    #[state(default = String::new())]
    log: String,
    body: view! {
        TextBlock { text: "0" on_tapped: |this| { log = format!("{}{}", this.position.x, suffix); } }
        TextBlock {
            text: "1"
            on_tapped: |event| {
                this.note("before");
                let this = event.position.x;
                log = format!("{}{this}{}", log, suffix);
            }
        }
        Source {
            on_pick: |this| { log = format!("{this}{}", suffix); }
            on_done: || this.note("done")
        }
        for it in items {
            TextBlock { text: it.name on_tapped: |_event| { this.note(&it.name()); } }
        }
    },
}

#[elwindui::component]
impl ThisElsewhere {}

impl ThisElsewhere {
    fn note(&self, text: &str) {
        self.set_log(format!("noted {text}"));
    }
}

#[elwindui::component(inherits Control)]
struct ThisElsewhereTemplate {
    #[prop(default = String::from("!"))]
    suffix: String,
    template: template_view!(|parent: Self| {
        VerticalLayout {
            TextBlock {
                text: "0"
                on_tapped: |this| { parent.set_suffix(format!("{}{}", this.position.x, parent.suffix())); }
            }
            TextBlock { text: "1" on_tapped: |_event| { let this = "local"; parent.set_suffix(this.to_string()); } }
        }
    }),
}

#[elwindui::component]
impl ThisElsewhereTemplate {}

#[test]
fn this_is_free_outside_a_row_and_is_the_component_where_nothing_hides_it() {
    let view = ThisElsewhere::new();
    tap(&view, 0);
    assert_eq!(view.log(), "7!");
    tap(&view, 1);
    assert_eq!(view.log(), "noted before7!");
    let source = view.visual_children().remove(2);
    let source = source.as_any().downcast_ref::<Source>().expect("a Source");
    source.pick().expect("wired")(3);
    assert_eq!(view.log(), "3!");
    source.done().expect("wired")();
    assert_eq!(view.log(), "noted done");
    tap(&view, 3);
    assert_eq!(view.log(), "noted a");

    let view = ThisElsewhereTemplate::new();
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 100.0,
            height: 100.0,
        },
    );
    tap(&view, 0);
    assert_eq!(view.suffix(), "7!");
    tap(&view, 1);
    assert_eq!(view.suffix(), "local");
}
