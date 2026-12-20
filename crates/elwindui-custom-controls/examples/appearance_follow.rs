//! Fixture for NAT-11 of `tests/e2e/native-appearance-theme-switch.md` (Issue #316 H-2 / H-5).
//!
//! An unthemed window with self-drawn chrome (`CustomTabView`, `CustomGridSplitter`) and one native
//! button per `appearance` value. Every `observe_platform_appearance` call and every button press
//! prints one `[appearance]` line to stderr with the number of calls so far and the effective
//! value. With `ELWINDUI_PERF_TRACE=1` the chrome's appearance refreshes are in the same stream as
//! `[perf] invalidation_request` lines, so a run can count both.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::environment::application_environment;
use elwindui::core::layout::GridLength;
use elwindui::core::theme::{
    Appearance, AppearanceEnvironment, observe_platform_appearance, platform_prefers_dark,
};
use elwindui::core::ui::WindowExt;
use std::cell::Cell;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

fn report(event: &str) {
    eprintln!(
        "[appearance] {event} calls={} prefers_dark={:?}",
        CALLS.get(),
        platform_prefers_dark()
    );
}

fn force(appearance: Appearance) {
    application_environment().set::<AppearanceEnvironment>(appearance);
    report(&format!("set={appearance:?}"));
}

#[elwindui::component(inherits Window)]
struct AppearanceFollowWindow {
    body: view! {
        title: "Appearance follow"
        width: 560.0
        height: 320.0
        content: VerticalLayout {
            HorizontalLayout {
                Button { text: "System" on_click: || { force(Appearance::System); } }
                Button { text: "Light" on_click: || { force(Appearance::Light); } }
                Button { text: "Dark" on_click: || { force(Appearance::Dark); } }
            }
            Grid {
                height: 240.0
                columns: [GridLength::Star(1.0), GridLength::Fixed(12.0), GridLength::Star(1.0)]
                elwindui_custom_controls::CustomTabView {
                    Grid::column: 0
                    elwindui_custom_controls::CustomTabViewItem { header: "First" TextBlock { text: "First page" } }
                    elwindui_custom_controls::CustomTabViewItem { header: "Second" TextBlock { text: "Second page" } }
                }
                elwindui_custom_controls::CustomGridSplitter { Grid::column: 1 }
            }
        }
    },
}

#[elwindui::component]
impl AppearanceFollowWindow {}

#[elwindui::main]
fn main() {
    let window = AppearanceFollowWindow::new();
    window.show();
    let subscription = observe_platform_appearance(|| {
        CALLS.set(CALLS.get() + 1);
        report("observed");
    });
    // The fixture observes until the process ends; `main` returns once the window is shown.
    std::mem::forget(subscription);
    report("start");
}
