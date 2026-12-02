// `#[elwindui::viewmodel] mod document_view_model { .. }` (in `main.rs`) doesn't keep its `mod`
// wrapper past expansion — `DocumentViewModel` ends up declared directly at the crate root.
use crate::DocumentViewModel;
use crate::ui::rounded_panel::{RoundedPanel, RoundedPanelExt};

// A composed view, not a control template: written as a `body` over `Grid` so the editor and
// the status line are public content to accessibility. A `template:` is private chrome of the
// control, which accessibility does not expose (`docs/specs/accessibility_spec.md` §4, Issue #359).
#[elwindui::component(inherits Grid)]
struct DocumentView {
    #[bindable]
    doc: std::rc::Rc<DocumentViewModel>,

    // `Grid` (not `VerticalLayout`) for the outer split: `VerticalLayout`'s main axis is always
    // "Auto" (each child's own natural size) — a `TextArea` inside a `VerticalLayout` would only
    // ever get its own small natural height, never the remaining window space. `Grid`'s
    // `GridLength::Star` row does actually fill whatever's left after the status bar's `Auto` row
    // takes its own height.
    body: view! {
        rows: [elwindui::core::layout::GridLength::Star(1.0), elwindui::core::layout::GridLength::Auto]
        columns: [elwindui::core::layout::GridLength::Star(1.0)]
        TextArea { text <=> doc.content, Grid::row: 0 }
        HorizontalLayout {
            Grid::row: 1
            TextBlock {
                text: doc.file_name
                margin: 4.0
            }
            RoundedPanel { label: t!("notepad-status-chars", count: doc.char_count) }
        }
    },
}

#[elwindui::component]
impl DocumentView {}
