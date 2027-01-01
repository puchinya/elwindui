// Issue #468: what `#[label(..)]` takes, and a function of the same name as a generated one.
#[elwindui::dsl_enum]
enum NumberLabel {
    #[label(5)]
    A,
}

#[elwindui::dsl_enum]
enum TwoLabels {
    #[label("a")]
    #[label("b")]
    A,
}

#[elwindui::dsl_enum]
enum Written {
    A,
}

impl Written {
    fn label(&self) -> String {
        String::new()
    }
}

fn main() {}
