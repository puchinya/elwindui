//! Issue #439: `#[computed]` fields that read an `#[environment]` field, and sibling field
//! references inside an action body's `format!` arguments (docs/specs/dsl_spec.md §3, §4).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::environment::application_environment;
use std::cell::RefCell;
use std::rc::Rc;

// Each test sets its own key, so tests sharing a harness thread cannot affect each other.
#[elwindui::environment_key(name = computed_scale, value = i32, default = 1)]
pub struct ComputedScale;

#[elwindui::environment_key(name = computed_unit, value = String, default = String::from("px"))]
pub struct ComputedUnit;

#[elwindui::component(inherits VerticalLayout)]
struct ScaledView {
    #[prop(default = 10i32)]
    size: i32,

    #[computed(expr = size * scale)]
    scaled: i32,

    #[computed(expr = format!("{scaled}{}", unit))]
    label: String,

    #[environment(computed_scale)]
    scale: i32,

    #[environment(computed_unit)]
    unit: String,

    body: view! {
        #[id("text")]
        let text_block = TextBlock { text: label };
        text_block
    },
}

#[elwindui::component]
impl ScaledView {}

#[test]
fn a_computed_field_follows_the_environment_from_mount_on() {
    let environment = application_environment();
    environment.set::<ComputedScale>(3);
    let view = ScaledView::new();
    assert_eq!((view.scaled(), view.label().as_str()), (30, "30px"));
    assert_eq!(view.text().text.borrow().as_str(), "30px");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let _subscription = view.subscribe_property_changed({
        let view = Rc::downgrade(&view);
        let seen = seen.clone();
        move |property| {
            let view = view.upgrade().unwrap();
            assert_eq!(
                view.label(),
                "40px",
                "notified before the chain was current"
            );
            seen.borrow_mut().push(property);
        }
    });
    environment.set::<ComputedScale>(4);
    assert_eq!(
        *seen.borrow(),
        [
            ScaledViewProperty::scaled,
            ScaledViewProperty::label,
            ScaledViewProperty::scale,
        ]
    );
    assert_eq!(view.text().text.borrow().as_str(), "40px");
}

#[elwindui::environment_key(name = computed_model_scale, value = i32, default = 1)]
pub struct ComputedModelScale;

#[elwindui::component]
struct ScaledModel {
    #[prop(default = 10i32)]
    size: i32,

    #[environment(computed_model_scale)]
    scale: i32,

    #[computed(expr = size * scale)]
    scaled: i32,
}

#[elwindui::component]
impl ScaledModel {}

#[test]
fn a_view_less_component_computed_field_reads_the_environment() {
    application_environment().set::<ComputedModelScale>(3);
    let model = ScaledModel::new();
    assert_eq!(model.scaled(), 30);
    model.set_size(20);
    assert_eq!(model.scaled(), 60);
}

#[elwindui::viewmodel]
mod item_vm {
    pub struct ItemViewModel {
        #[observable(default = 0i32)]
        id: i32,
    }
}

#[elwindui::viewmodel]
mod action_vm {
    use super::ItemViewModel;
    use std::rc::Rc;

    pub struct ActionViewModel {
        #[observable(default = 2i32)]
        count: i32,

        #[observable(default = String::new())]
        message: String,

        #[observable(default = Vec::new())]
        items: Vec<ItemViewModel>,
    }

    impl ActionViewModel {
        fn describe(&self) {
            message = format!("{} {count} {n}", count, n = count + 1);
        }

        fn append(&self) {
            message = format!("{message}!");
        }

        fn describe_parameter(&self, count: i32) {
            message = format!("{count}/{}", count);
        }

        fn local_binding(&self) {
            let mut count = count + 10;
            count = count + 1;
            message = format!("{count}");
        }

        fn increment(&self) {
            count = count + 1;
        }

        fn add_item(&self) {
            items.push(ItemViewModel::new());
            message = format!("{} items", items.len());
        }

        fn add_to_local(&self) {
            let mut items: Vec<Rc<ItemViewModel>> = Vec::new();
            items.push(ItemViewModel::new());
            message = format!("{} local", items.len());
        }

        async fn describe_later(&self) {
            message = format!("later {count}");
        }
    }
}

#[test]
fn an_action_body_reads_fields_in_format_arguments() {
    let vm = ActionViewModel::new();
    vm.describe();
    assert_eq!(vm.message(), "2 2 3");
    vm.append();
    assert_eq!(vm.message(), "2 2 3!");
    vm.increment();
    vm.describe();
    assert_eq!(vm.message(), "3 3 4");
    vm.add_item();
    assert_eq!((vm.message().as_str(), vm.items().len()), ("1 items", 1));
}

#[test]
fn an_action_body_prefers_parameters_and_locals_to_fields() {
    let vm = ActionViewModel::new();
    vm.describe_parameter(7);
    assert_eq!(vm.message(), "7/7");
    vm.local_binding();
    assert_eq!((vm.message().as_str(), vm.count()), ("13", 2));
    vm.add_to_local();
    assert_eq!((vm.message().as_str(), vm.items().len()), ("1 local", 0));
}

struct InlineDispatcher;

impl elwindui::core::task::Dispatcher for InlineDispatcher {
    fn enqueue(&self, job: Box<dyn FnOnce() + Send + 'static>) {
        job();
    }
}

#[test]
fn an_async_action_body_reads_fields_in_format_arguments() {
    elwindui::core::task::set_current(elwindui::core::task::LocalExecutor::new(InlineDispatcher));
    let vm = ActionViewModel::new();
    vm.describe_later();
    assert_eq!(vm.message(), "later 2");
}
