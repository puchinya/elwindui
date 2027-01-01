// Issue #468: literals of a view that are wrong whatever happens when it runs.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
use elwindui::component;

#[component(inherits VerticalLayout)]
struct Gauge {
    #[param]
    #[length(1..=3)]
    unit: String,
    #[prop(default = 0)]
    #[range(0..=100)]
    amount: i32,
    body: view! { TextBlock { text: unit } },
}

#[component]
impl Gauge {}

#[component(inherits VerticalLayout)]
struct Colors {
    #[prop(default = true)]
    on: bool,
    body: view! {
        background: "red"
        Rectangle { fill: "#12" }
        Rectangle { fill: if on { "#112233" } else { "#11223" } }
        TextBlock { text: "#zz", foreground: once!("#zzzzzz") }
        for i in numbers {
            if on { Rectangle { fill: "#12345g" } }
        }
        TextBlock { text: "popup", context_popup: view! { Rectangle { fill: "blue" } } }
    },
    #[prop(default = vec![1])]
    numbers: Vec<i32>,
}

#[component]
impl Colors {}

#[component(inherits VerticalLayout)]
struct Gauges {
    body: view! {
        Gauge { unit: "kg", amount: 101 }
        Gauge { unit: "long", amount: 100 }
    },
}

#[component]
impl Gauges {}

fn main() {
    let _ = elwindui::new!(Gauge(unit: "kg", amount: -1));
    let _ = elwindui::template_view!(|target: elwindui::ui::ContentControl| {
        Rectangle { fill: "#fffff" }
    });
}
