// `docs/specs/dsl_spec.md` §5: a `for` row may hold `if`, `match`, `if let` and `for`, but not an
// element declared with `let`, which exists once; and content that holds one element needs one in
// every branch, inside a row too.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

#[elwindui::component(inherits VerticalLayout)]
struct LetInRow {
    #[prop(default = Vec::new())]
    names: Vec<String>,

    body: view! {
        let shared = TextBlock { text: "once" };
        for name in names {
            TextBlock { text: name }
            shared
        }
    },
}

#[elwindui::component]
impl LetInRow {}

#[elwindui::component(inherits VerticalLayout)]
struct LetInBranchOfRow {
    #[prop(default = Vec::new())]
    names: Vec<String>,

    body: view! {
        let shared = TextBlock { text: "once" };
        for name in names {
            VerticalLayout {
                if name == "x" { shared }
            }
        }
    },
}

#[elwindui::component]
impl LetInBranchOfRow {}

#[elwindui::component(inherits VerticalLayout)]
struct EmptySingleContent {
    #[prop(default = Vec::new())]
    names: Vec<String>,

    body: view! {
        for name in names {
            ContentControl {
                if name == "x" { TextBlock { text: "x" } }
            }
        }
    },
}

#[elwindui::component]
impl EmptySingleContent {}

fn main() {}
