//! Issue #468: `#[range]`, `#[step]` and `#[length]` (`docs/specs/dsl_spec.md` §6).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use elwindui::component;
use elwindui::core::accessibility::AccessibilityAction;
use elwindui::core::ui::UIElementExt;

#[elwindui::viewmodel]
mod form_model {
    pub struct Form {
        #[observable(default = "abc")]
        #[length(3..=5)]
        name: String,

        #[observable(default = 0.5)]
        #[range(0.0..=0.7)]
        #[step(0.1)]
        volume: f32,

        #[observable(default = None)]
        #[range(0..10)]
        rank: Option<i32>,

        #[computed(expr = format!("{name}!"))]
        shouted: String,
    }
}

fn count_notifications(
    form: &Rc<Form>,
) -> (Rc<Cell<usize>>, elwindui::core::reactive::Subscription) {
    let count = Rc::new(Cell::new(0));
    let seen = count.clone();
    let subscription = form.subscribe_property_changed(move |_| seen.set(seen.get() + 1));
    (count, subscription)
}

#[test]
fn an_assignment_that_breaks_a_constraint_is_ignored() {
    let form = Form::new();
    let (notified, _subscription) = count_notifications(&form);
    for allowed in ["abcd", "あいうえお", "xyz"] {
        form.set_name(allowed.to_string());
        assert_eq!(form.name(), allowed);
    }
    notified.set(0);
    form.set_name("ab".to_string());
    form.set_name("abcdef".to_string());
    assert_eq!((form.name(), form.shouted()), ("xyz".into(), "xyz!".into()));
    assert_eq!(notified.get(), 2, "only the field itself is announced");
}

#[test]
fn bounds_steps_and_none() {
    let form = Form::new();
    for allowed in [0.0, 0.1 + 0.2, 0.7] {
        form.set_volume(allowed);
        assert_eq!(form.volume(), allowed);
    }
    for refused in [0.71, 0.25, -0.1, 0.8, f32::NAN, f32::INFINITY] {
        form.set_volume(refused);
        assert_eq!(form.volume(), 0.7);
    }
    for allowed in [Some(0), Some(9), None] {
        form.set_rank(allowed);
        assert_eq!(form.rank(), allowed);
    }
    form.set_rank(Some(10));
    form.set_rank(Some(-1));
    assert_eq!(form.rank(), None);
}

#[component(inherits VerticalLayout)]
struct Editor {
    #[bindable]
    form: Rc<Form>,
    #[param]
    #[length(1..=20)]
    title: String,
    #[prop(default = 5)]
    #[range(-10..=100)]
    #[step(5)]
    size: i32,
    body: view! {
        #[id("area")]
        let area = TextArea { text <=> form.name };
        #[id("slider")]
        let slider = Slider { min: 0.0, max: 1.0, value <=> form.volume };
        #[id("caption")]
        let caption = TextBlock { text: format!("{title}{size}") };
        VerticalLayout { area slider caption }
    },
}

#[component]
impl Editor {}

fn shown(area: &Rc<elwindui::ui::TextArea>) -> String {
    let semantics = area.intrinsic_accessibility_semantics();
    semantics
        .and_then(|semantics| semantics.value)
        .expect("an input has a value")
}

fn position(slider: &Rc<elwindui::ui::Slider>) -> f32 {
    let semantics = slider.intrinsic_accessibility_semantics();
    let range = semantics.and_then(|semantics| semantics.state.value_range);
    range.expect("a slider has a range").value as f32
}

#[test]
fn an_input_returns_to_the_value_that_was_kept() {
    let form = Form::new();
    let editor = elwindui::new!(Editor(form: form.clone(), title: "T"));
    let (notified, _subscription) = count_notifications(&form);
    let types = |text: &str| {
        editor
            .area()
            .perform_accessibility_action(AccessibilityAction::SetText(text.to_string()))
    };
    types("abcd");
    assert_eq!(
        (form.name(), shown(&editor.area())),
        ("abcd".into(), "abcd".into())
    );
    // The same refused text again must be taken back again.
    for _ in 0..2 {
        notified.set(0);
        types("abcdef");
        assert_eq!(
            (form.name(), shown(&editor.area())),
            ("abcd".into(), "abcd".into())
        );
        assert_eq!(notified.get(), 1);
    }
    for refused in [0.75, 0.25] {
        editor
            .slider()
            .perform_accessibility_action(AccessibilityAction::SetValue(refused));
        assert_eq!((form.volume(), position(&editor.slider())), (0.5, 0.5));
    }
}

#[test]
fn a_property_of_a_component_keeps_its_value() {
    let editor = elwindui::new!(Editor(form: Form::new(), title: "T", size: -10));
    let caption = || editor.caption().text.borrow().clone();
    assert_eq!((editor.size(), caption()), (-10, "T-10".into()));
    editor.set_size(100);
    for refused in [101, -15, 7, i32::MIN, i32::MAX] {
        editor.set_size(refused);
        assert_eq!((editor.size(), caption()), (100, "T100".into()));
    }
}

#[component(inherits VerticalLayout)]
struct Host {
    #[prop(default = Form::new())]
    form: Rc<Form>,
    #[prop(default = 10)]
    size: i32,
    #[prop(default = "host".to_string())]
    title: String,
    body: view! {
        #[id("editor")]
        let editor = Editor { form: form, title: title, size: size };
        editor
    },
}

#[component]
impl Host {}

#[test]
fn an_attribute_that_changes_is_checked_like_an_assignment() {
    let host = Host::new();
    host.set_size(20);
    host.set_size(21);
    assert_eq!(host.editor().size(), 20);
    host.set_size(25);
    assert_eq!(host.editor().size(), 25);
}

fn panic_message(run: impl FnOnce()) -> String {
    let panic = catch_unwind(AssertUnwindSafe(run)).expect_err("the first value is refused");
    panic.downcast_ref::<String>().cloned().unwrap_or_default()
}

#[test]
fn a_first_value_that_breaks_a_constraint_panics() {
    let size = Cell::new(7);
    let message = panic_message(|| {
        elwindui::new!(Editor(form: Form::new(), title: "T", size: size.get()));
    });
    assert_eq!(
        message,
        "`Editor.size` cannot start as `7`: the value must satisfy `#[step(5)]`"
    );
    let title = String::new();
    let message = panic_message(|| {
        elwindui::new!(Editor(form: Form::new(), title: title.clone()));
    });
    assert!(
        message.contains("`Editor.title` cannot start as `\"\"`"),
        "{message}"
    );
    let message = panic_message(|| {
        elwindui::new!(Host(size: size.get()));
    });
    assert!(
        message.contains("`Editor.size` cannot start as `7`"),
        "{message}"
    );
}

/// Without a `view!`, and inherited.
#[component(inherits Control)]
struct Gauge {
    #[param]
    #[range(1..=9)]
    scale: u8,
    #[prop]
    #[range(0..100)]
    amount: u64,
}

#[component]
impl Gauge {}

#[component(inherits crate::Gauge)]
struct NamedGauge {
    #[prop(default = "gauge")]
    #[length(1..=8)]
    name: String,
}

#[component]
impl NamedGauge {}

#[test]
fn a_component_without_a_view_checks_its_own_and_inherited_fields() {
    let gauge = NamedGauge::new(1);
    gauge.set_amount(99);
    gauge.set_amount(100);
    gauge.set_name(String::new());
    assert_eq!((gauge.amount(), gauge.name()), (99, "gauge".into()));
    let zero = Cell::new(0);
    panic_message(|| drop(NamedGauge::new(zero.get())));
    panic_message(|| drop(Gauge::new(zero.get())));
}

/// A derived component with a view keeps the checks of the base, whose storage it embeds.
#[component(inherits crate::Editor)]
struct DerivedEditor {
    #[prop(default = 15)]
    start: i32,
    body: view! { size: start },
}

#[component]
impl DerivedEditor {}

#[test]
fn an_inherited_property_is_checked_for_every_way_to_set_it() {
    let editor = elwindui::new!(DerivedEditor(form: Form::new(), title: "D"));
    assert_eq!(editor.size(), 15);
    editor.set_start(16);
    assert_eq!(editor.size(), 15);
    editor.set_start(20);
    assert_eq!(editor.size(), 20);
    editor.set_size(3);
    assert_eq!(editor.size(), 20);
    let start = Cell::new(3);
    let message = panic_message(|| {
        elwindui::new!(DerivedEditor(form: Form::new(), title: "D", start: start.get()));
    });
    assert!(
        message.contains("`Editor.size` cannot start as `3`"),
        "{message}"
    );
}
