// Issue #468: `#[elwindui::dsl_struct]` is for a struct with named fields.
#[elwindui::dsl_struct]
struct Pair(i32, i32);

#[elwindui::dsl_struct]
enum NotAStruct {
    A,
}

fn main() {}
