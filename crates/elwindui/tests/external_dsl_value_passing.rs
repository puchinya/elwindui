//! Issue #464: `dsl_value_passing.rs` for a base that another crate declares.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::rc::Rc;

use elwindui::component;
use elwindui::core::graphics::{Brush, Color};
use elwindui::core::ui::{LayoutExt as _, UIElementExt};
use elwindui::ui::TextBlock;
use elwindui_external_component_fixture as external;
use elwindui_external_component_fixture::ExternalEntry;

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn shown(view: &impl UIElementExt) -> Vec<String> {
    view.visual_children().iter().flat_map(texts).collect()
}

#[component(inherits external::ExternalEntryCard)]
struct Card {
    #[param]
    own: String,
    #[prop(default = Some("first".to_string()))]
    mine: Option<String>,
    body: view! { title: format!("{own}-{}", entry.label) tail: mine },
}

#[component]
impl Card {}

/// The base input is set from a value that the view goes on reading.
#[component(inherits external::ExternalEntryBase)]
struct SetsEntry {
    #[bindable]
    own: Rc<ExternalEntry>,
    #[param]
    own_mark: Option<String>,
    body: view! {
        entry: own mark: own_mark note: format!("n-{}", own.label)
        external::ExternalEntryBase { entry: own, mark: own_mark, tail: own_mark }
        external::ExternalEntryBase { entry: own, mark: "literal", tail: "literal" }
        TextBlock { text: own.label }
    },
}

#[component]
impl SetsEntry {}

#[test]
fn values_reach_a_base_and_elements_of_another_crate() {
    let entry = ExternalEntry::new();
    let view = SetsEntry::new(entry.clone(), Some("m".into()));
    let expect = |label: &str| {
        [
            format!("{label}/Some(\"m\")/1/n-{label}/None"),
            format!("{label}/Some(\"m\")/1/-/Some(\"m\")"),
            format!("{label}/Some(\"literal\")/1/-/Some(\"literal\")"),
            label.to_string(),
        ]
    };
    assert_eq!(shown(&*view), expect("init"));
    entry.set_label("x".into());
    assert_eq!(shown(&*view), expect("x"));
}

#[test]
fn new_names_the_inputs_inherited_from_another_crate() {
    let entry = ExternalEntry::new();
    let mark = Some("m".to_string());
    let view = elwindui::new!(Card(entry: entry.clone(), mark: mark, own: "o", size: 2));
    assert_eq!(shown(&*view), ["init/Some(\"m\")/2/o-init/Some(\"first\")"]);
    entry.set_label("x".into());
    view.set_mine(None);
    assert_eq!(shown(&*view), ["x/Some(\"m\")/2/o-x/None"]);

    let view = elwindui::new!(external::ExternalEntryCard(entry: entry, mark: None, title: "t"));
    assert_eq!(shown(&*view), ["x/None/1/t/None"]);
}

#[component(inherits external::ExternalEntryCard)]
struct PlainCard {
    body: view! {},
}

#[component]
impl PlainCard {}

/// No value is dropped when the named component is itself of another crate and inherits the input.
#[test]
fn new_sets_every_inherited_input_of_a_component_of_another_crate() {
    let entry = ExternalEntry::new;
    let tail = Some("t".to_string());
    let view = elwindui::new!(external::ExternalEntryCard(
        entry: entry(), mark: Some("m".to_string()), size: 5, note: "note", tail: tail
    ));
    assert_eq!(shown(&*view), ["init/Some(\"m\")/5/note/Some(\"t\")"]);

    let view = elwindui::new!(external::ExternalEntryCard(
        entry: entry(), mark: None, tail: "text", title: "title"
    ));
    assert_eq!(shown(&*view), ["init/None/1/title/Some(\"text\")"]);

    let fill = Brush::Solid(Color::rgb(1, 2, 3));
    let view = elwindui::new!(external::ExternalEntryCard(
        entry: entry(), mark: None, background: fill.clone()
    ));
    assert_eq!(view.background(), Some(fill));

    let view = elwindui::new!(external::ExternalEntryBase(
        entry: entry(), mark: "text", note: "note", tail: "tail"
    ));
    assert_eq!(shown(&*view), ["init/Some(\"text\")/1/note/Some(\"tail\")"]);

    let view = elwindui::new!(PlainCard(
        entry: entry(), mark: None, note: "note", tail: Some("t".to_string())
    ));
    assert_eq!(shown(&*view), ["init/None/1/note/Some(\"t\")"]);
}
