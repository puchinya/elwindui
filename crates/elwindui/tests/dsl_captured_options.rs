//! Issue #468: `if let` and `match` on a value that a standalone `template_view!` captures.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths, dead_code)]

use std::rc::Rc;

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::ui::{ControlTemplate, ControlTemplateContext, UIElementExt};
use elwindui::ui::TextBlock;

#[elwindui::viewmodel]
mod models {
    pub struct Model {
        #[observable(default = "model".to_string())]
        name: String,
    }
}

#[component(inherits Control)]
struct Host {
    #[prop(default = 1)]
    n: i32,
    template: template_view!(|control: Self| { TextBlock { text: "default" } }),
}

#[component]
impl Host {}

#[derive(Clone)]
struct Settings {
    title: Option<String>,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Plain,
    Named(String),
}

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn built(template: &ControlTemplate<Host>, control: &Rc<Host>) -> Rc<dyn UIElementExt> {
    template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    })
}

#[test]
fn a_captured_option_is_matched_by_every_build() {
    let title: Option<String> = Some("title".into());
    let missing: Option<String> = None;
    let model: Option<Rc<Model>> = Some(Model::new());
    let kept = model.clone().unwrap();
    let settings = Settings {
        title: Some("field".into()),
        kind: Kind::Named("named".into()),
    };
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            if let Some(text) = title {
                TextBlock { text: text }
            }
            if let Some(nothing) = missing {
                TextBlock { text: nothing }
            } else {
                TextBlock { text: "missing" }
            }
            if let Some(vm) = model {
                TextBlock { text: vm.name }
            }
            if let Some(field) = settings.title {
                TextBlock { text: format!("{field}!") }
            }
            match settings.kind {
                Kind::Named(name) => TextBlock { text: name },
                _ => TextBlock { text: "plain" },
            }
        }
    });
    let control = Host::new();
    let expected = ["title", "missing", "model", "field!", "named"];
    let first = built(&template, &control);
    assert_eq!(texts(&first), expected);
    let second = built(&template, &control);
    assert_eq!(texts(&second), expected);
    kept.set_name("renamed".into());
    assert_eq!(texts(&first)[2], "renamed");
    assert_eq!(texts(&second)[2], "renamed");
}
