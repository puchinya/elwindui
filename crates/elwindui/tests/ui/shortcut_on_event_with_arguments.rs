// Issue #362: a keyboard shortcut raises its event without event arguments, so `#[shortcut]` on
// an event whose handler takes them (`on_tapped: TappedEventArgs`) is a compile error rather than
// a panic on the first key press.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[elwindui::component(inherits VerticalLayout)]
struct TappedShortcut {
    body: view! {
        Rectangle {
            #[shortcut("Ctrl+D")]
            on_tapped: |e| { let _ = e; }
        }
    },
}

#[elwindui::component]
impl TappedShortcut {}

fn main() {}
