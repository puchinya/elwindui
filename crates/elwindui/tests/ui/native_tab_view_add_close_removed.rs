// Issue #334: native `TabView` is page switching only. Its former add/close surface
// (`TabView.on_new_tab`, `TabViewItem.closable`/`on_close`) is gone, so declaring it is an error;
// `CustomTabView` owns add/close requests.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

#[elwindui::component(inherits VerticalLayout)]
struct RemovedNewTab {
    body: view! {
        TabView {
            on_new_tab: || {}
        }
    },
}

#[elwindui::component]
impl RemovedNewTab {}

#[elwindui::component(inherits VerticalLayout)]
struct RemovedClose {
    body: view! {
        TabView {
            TabViewItem {
                header: "A"
                closable: true
                on_close: || {}
            }
        }
    },
}

#[elwindui::component]
impl RemovedClose {}

fn main() {}
