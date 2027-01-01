// Issue #468: constraints that mean nothing for a field, and literals that break them.
use elwindui::component;

#[component(inherits VerticalLayout)]
struct StepAlone {
    #[prop(default = 0)]
    #[step(5)]
    size: i32,
}

#[component(inherits VerticalLayout)]
struct LengthOfNumber {
    #[prop(default = 0)]
    #[length(0..=5)]
    size: i32,
}

#[component(inherits VerticalLayout)]
struct RangeOfText {
    #[prop(default = String::new())]
    #[range(0..=5)]
    name: String,
}

#[component(inherits VerticalLayout)]
struct EmptyRange {
    #[prop(default = 0)]
    #[range(5..5)]
    size: i32,
}

#[component(inherits VerticalLayout)]
struct OpenRange {
    #[prop(default = 0)]
    #[range(5..)]
    size: i32,
}

#[component(inherits VerticalLayout)]
struct Fraction {
    #[prop(default = 0)]
    #[range(0..=1.5)]
    size: i32,
}

#[component(inherits VerticalLayout)]
struct OfState {
    #[state(default = 0)]
    #[range(0..=1)]
    size: i32,
}

#[component(inherits VerticalLayout)]
struct Default {
    #[prop(default = -1)]
    #[range(0..=1)]
    size: i32,
}

#[component(inherits VerticalLayout)]
struct ImpliedDefault {
    #[length(3..=16)]
    name: String,
}

#[elwindui::viewmodel]
mod model {
    pub struct Model {
        #[observable(default = Some(0.25))]
        #[range(0..=1)]
        #[step(0.1)]
        volume: Option<f64>,
    }
}

fn main() {}
