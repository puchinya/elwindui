//! Issue #468: a field of any type that is `Clone` is stored, read and set; nothing is concluded
//! from the name of its type.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths, dead_code)]

use std::rc::Rc;

use elwindui::component;
use elwindui::core::ui::UIElementExt;
use elwindui::ui::TextBlock;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Point {
    label: String,
    x: i32,
}

fn named_point(label: &str, x: i32) -> Point {
    Point {
        label: label.into(),
        x,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Form {
    Empty,
    Named(String),
}

#[elwindui::environment_key(name = origin_point, value = Point, default = named_point("origin", 0))]
struct OriginPoint;

#[elwindui::viewmodel]
mod plots {
    use super::*;

    pub struct Plot {
        #[observable(default = named_point("p", 1))]
        point: Point,
        #[observable(default = Form::Empty)]
        shape: Form,
        #[observable(default = 'a')]
        letter: char,
        #[observable(default = 7)]
        byte: u8,
        #[observable(default = (1, "t".to_string()))]
        pair: (i32, String),
        #[observable(default = "r".to_string())]
        r#type: String,
        #[computed(expr = Point { label: format!("{}{letter}", point.label), x: point.x + byte as i32 })]
        moved: Point,
        #[computed(expr = moved.label)]
        moved_label: String,
    }

    impl Plot {
        fn rename(&self, label: &str) {
            shape = Form::Named(label.to_string());
            r#type = label.to_string();
        }
    }
}

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn shown(view: &impl UIElementExt) -> Vec<String> {
    view.visual_children().iter().flat_map(texts).collect()
}

#[component(inherits VerticalLayout)]
struct Plotter {
    #[bindable]
    vm: Rc<Plot>,
    #[param]
    fixed: Point,
    #[param(default = named_point("default", 3))]
    defaulted: Point,
    #[prop(default = named_point("prop", 4))]
    at: Point,
    #[state(default = Form::Empty)]
    shape: Form,
    #[prop]
    optional: Option<Point>,
    #[environment(origin_point)]
    origin: Point,
    #[computed(expr = origin.label)]
    origin_label: String,
    #[computed(expr = Point { x: at.x * 2, ..at })]
    doubled: Point,
    #[prop(default = 'z')]
    letter: char,
    #[prop(default = "k".to_string())]
    r#type: String,
    body: view! {
        TextBlock { text: format!("{} {} {} {}", fixed.x, defaulted.label, at.label, doubled.x) }
        TextBlock { text: format!("{} {letter} {}", origin_label, vm.moved_label) }
        TextBlock { text: r#type }
        if let Some(value) = optional {
            TextBlock { text: format!("{value:?}") }
        }
        match shape {
            Form::Named(name) => TextBlock { text: name },
            _ => TextBlock { text: "-" },
        }
    },
}

#[component]
impl Plotter {}

impl Plotter {
    fn show(&self, name: &str) {
        self.set_shape(Form::Named(name.to_string()));
    }
}

#[test]
fn a_field_holds_any_clone_type() {
    let vm = Plot::new();
    let view = Plotter::new(vm.clone(), named_point("fixed", 2));
    assert_eq!(shown(&*view), ["2 default prop 8", "origin z pa", "k", "-"]);
    view.set_at(named_point("moved", 5));
    view.set_letter('y');
    view.set_type("kind".into());
    view.set_optional(Some(named_point("some", 0)));
    view.show("named");
    vm.set_letter('b');
    assert_eq!(
        shown(&*view),
        [
            "2 default moved 10",
            "origin y pb",
            "kind",
            r#"Point { label: "some", x: 0 }"#,
            "named"
        ]
    );
}

#[test]
fn a_viewmodel_holds_any_clone_type() {
    let plot = Plot::new();
    assert_eq!(plot.moved(), named_point("pa", 8));
    plot.set_point(named_point("q", 2));
    plot.set_byte(1);
    assert_eq!(plot.moved(), named_point("qa", 3));
    plot.rename("new");
    assert_eq!(plot.shape(), Form::Named("new".into()));
    assert_eq!(plot.r#type(), "new");
    assert_eq!(plot.pair(), (1, "t".to_string()));
}
