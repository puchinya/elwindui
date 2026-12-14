// `#[elwindui::viewmodel] mod notepad_view_model { .. }` (in `main.rs`) doesn't keep its `mod`
// wrapper past expansion — `NotepadViewModel` ends up declared directly at the crate root.
use crate::NotepadViewModel;
use crate::ui::document_view::DocumentView;

// Demonstrates a same-crate sibling `#[elwindui::component]` reference resolved entirely through
// `component_frontend::same_crate_components` (no text-form counterpart existed —
// carried over from the now-removed `examples/notepad-inline`, which used it to show the mechanism
// works within a single file; here it instead demonstrates the same registry resolving across two
// files in the same crate, `notepad_window.rs`'s own declaration and use immediately below).
#[elwindui::component(inherits ContentControl)]
struct CustomCheckBox {
    #[prop(default = false)]
    is_checked: bool,
    #[prop(default = String::new())]
    label: String,

    // The Control's own settings (WinUI-style: behavior on the Control, visuals in the template).
    control: view! {
        tab_stop: true
        #[shortcut("Ctrl+D")]
        on_tapped: |e| { is_checked = !is_checked }
    },

    template: template_view!(|templated_parent: Self| {
        HorizontalLayout {
            if is_checked {
                Rectangle {
                    width: 16.0
                    height: 16.0
                    fill: "#0078D7"
                    stroke: "#000000"
                    stroke_width: 1.0
                }
            } else {
                Rectangle {
                    width: 16.0
                    height: 16.0
                    fill: "#FFFFFF"
                    stroke: "#000000"
                    stroke_width: 1.0
                }
            }
            TextBlock { text: label, foreground: "#ffffff" }
        }
    }),
}

#[elwindui::component]
impl CustomCheckBox {}

#[elwindui::component(inherits Window)]
struct NotepadWindow {
    #[bindable]
    vm: std::rc::Rc<NotepadViewModel>,

    body: view! {
        title: t!("notepad-app-title")
        left: 200.0
        top: 200.0
        width: 640.0
        height: 480.0

        menu_bar: MenuBar {
            MenuBarItem {
                text: t!("notepad-menu-file")
                Menu {
                    MenuItem { text: t!("notepad-menu-new"), shortcut: "n", on_select: vm.new_tab }
                    MenuItem { text: t!("notepad-menu-open"), shortcut: "o", on_select: vm.open }
                    MenuItem { text: t!("notepad-menu-save"), shortcut: "s", on_select: vm.save, enabled: vm.save_can_execute }
                }
            }
        }

        content: Grid {
            rows: [elwindui::core::layout::GridLength::Auto, elwindui::core::layout::GridLength::Star(1.0)]
            columns: [elwindui::core::layout::GridLength::Star(1.0)]
            HorizontalLayout {
                Grid::row: 0
                CustomCheckBox { label: t!("notepad-demo-checkbox") }
            }
            // Documents need add and close requests, which native TabView does not offer
            // (Issue #334): the templated CustomTabView requests them, the view model decides.
            elwindui_custom_controls::CustomTabView {
                Grid::row: 1
                show_add_button: true
                add_button_label: t!("notepad-add-tab")
                for doc in vm.documents {
                    elwindui_custom_controls::CustomTabViewItem {
                        header: doc.file_name
                        DocumentView { doc: doc }
                    }
                }
                selected_index <=> vm.active_tab
                on_add_request: vm.new_tab
                on_close_request: |index| vm.close_tab(index)
            }
        }
    },
}

#[elwindui::component]
impl NotepadWindow {}
