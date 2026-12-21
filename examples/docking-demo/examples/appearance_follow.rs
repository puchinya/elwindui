//! Fixture for NAT-11 of `tests/e2e/native-appearance-theme-switch.md` (Issue #316 H-2 / H-5).
//!
//! An unthemed window with the self-drawn chrome that follows the platform appearance
//! (`CustomTabView`, `CustomGridSplitter`, `DockingControl`), one native button per `appearance`
//! value and a **Sample** button. It writes to stderr:
//!
//! - `[appearance] observed calls=N` for every `observe_platform_appearance` call, and
//!   `[appearance] set=<value>` after a button changed the `appearance` value;
//! - `[sample] seq=N ...` only when **Sample** is pressed: the values read at that moment, without
//!   any help from the observer, and the render groups and fills of each chrome.
//!
//! With `ELWINDUI_PERF_TRACE=1` the `[perf]` lines of the repaints are in the same stream.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::environment::application_environment;
use elwindui::core::graphics::{Brush, Color};
use elwindui::core::layout::{GridLength, Orientation};
use elwindui::core::theme::{
    Appearance, AppearanceEnvironment, observe_platform_appearance, platform_prefers_dark,
};
use elwindui::core::ui::{Grid, LayoutExt, Rectangle, RectangleExt, UIElementExt, WindowExt};
use elwindui_custom_controls::{CustomGridSplitter, CustomTabView};
use elwindui_docking::DockingControl;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
    static SAMPLES: Cell<usize> = const { Cell::new(0) };
    static CONTENT: RefCell<Vec<Rc<dyn UIElementExt>>> = const { RefCell::new(Vec::new()) };
}

fn force(appearance: Appearance) {
    application_environment().set::<AppearanceEnvironment>(appearance);
    eprintln!("[appearance] set={appearance:?}");
}

/// What identifies the repaints of each chrome in the trace, and the fills it paints now.
#[derive(Default)]
struct Chrome {
    tabs: Vec<u64>,
    splitter: Vec<u64>,
    docking: Vec<u64>,
    splitter_fills: Vec<String>,
    docking_fills: Vec<String>,
}

fn hex(brush: Option<Brush>) -> Option<String> {
    match brush {
        Some(Brush::Solid(Color { r, g, b, a })) => Some(format!("{r:02x}{g:02x}{b:02x}{a:02x}")),
        _ => None,
    }
}

impl Chrome {
    /// Collects the tab view itself, the splitter's parts and the docking runtime's own chrome.
    /// The tab views and splitters nested in `DockingControl` are left out of `docking`, because
    /// they follow the appearance through their own subscription.
    fn collect(&mut self, node: &Rc<dyn UIElementExt>, in_docking: bool) {
        let any = node.as_any();
        let is_tabs = any.is::<CustomTabView>();
        let is_splitter = any.is::<CustomGridSplitter>();
        if in_docking && (is_tabs || is_splitter) {
            return;
        }
        if is_tabs {
            self.tabs.push(node.render_group_id());
            return;
        }
        if is_splitter {
            self.collect_splitter(node);
            return;
        }
        let in_docking = in_docking || any.is::<DockingControl>();
        if in_docking {
            self.docking.push(node.render_group_id());
            if let Some(grid) = any.downcast_ref::<Grid>() {
                self.docking_fills.extend(hex(grid.background()));
            }
        }
        for child in node.visual_children() {
            self.collect(&child, in_docking);
        }
    }

    fn collect_splitter(&mut self, node: &Rc<dyn UIElementExt>) {
        for child in node.visual_children() {
            if let Some(rectangle) = child.as_any().downcast_ref::<Rectangle>() {
                self.splitter.push(child.render_group_id());
                self.splitter_fills.extend(hex(rectangle.fill()));
            }
            self.collect_splitter(&child);
        }
    }
}

fn ids(ids: &[u64]) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

fn sample() {
    let mut chrome = Chrome::default();
    for element in CONTENT.with_borrow(Clone::clone) {
        chrome.collect(&element, false);
    }
    SAMPLES.set(SAMPLES.get() + 1);
    eprintln!(
        "[sample] seq={} setting={:?} prefers_dark={:?} calls={} tabs={} splitter={} docking={} \
         splitter_fills={} docking_fills={}",
        SAMPLES.get(),
        application_environment().get::<AppearanceEnvironment>(),
        platform_prefers_dark(),
        CALLS.get(),
        ids(&chrome.tabs),
        ids(&chrome.splitter),
        ids(&chrome.docking),
        chrome.splitter_fills.join(","),
        chrome.docking_fills.join(","),
    );
}

#[elwindui::component(inherits VerticalLayout)]
struct AppearanceFollowSurface {
    #[computed(expr = elwindui_docking::DockItemId::from("document"))]
    document: elwindui_docking::DockItemId,
    #[computed(expr = elwindui_docking::DockItemId::from("tool"))]
    tool: elwindui_docking::DockItemId,
    #[computed(expr = elwindui_docking::DockGroupId::from("documents"))]
    documents: elwindui_docking::DockGroupId,
    #[computed(expr = elwindui_docking::DockGroupId::from("tools"))]
    tools: elwindui_docking::DockGroupId,
    #[computed(expr = Orientation::Horizontal)]
    horizontal: Orientation,
    body: view! {
        on_mount {
            CONTENT.set(this.visual_children());
        }
        let document_group = elwindui_docking::DockGroup {
            id: documents
            elwindui_docking::DockItem { id: document title: "Document" TextBlock { text: "Document" } }
        };
        // A tool group: its content header is chrome of the docking runtime itself.
        let tool_group = elwindui_docking::DockGroup {
            id: tools
            tab_strip_position: elwindui_docking::TabStripPosition::Bottom
            compact_tabs: true
            elwindui_docking::DockItem { id: tool title: "Tool" TextBlock { text: "Tool" } }
        };
        let root = elwindui_docking::DockSplitPanel {
            orientation: horizontal
            document_group
            tool_group
        };
        HorizontalLayout {
            Button { text: "System" on_click: || { force(Appearance::System); } }
            Button { text: "Light" on_click: || { force(Appearance::Light); } }
            Button { text: "Dark" on_click: || { force(Appearance::Dark); } }
            Button { text: "Sample" on_click: || { sample(); } }
        }
        Grid {
            height: 120.0
            columns: [GridLength::Star(1.0), GridLength::Fixed(12.0), GridLength::Star(1.0)]
            elwindui_custom_controls::CustomTabView {
                Grid::column: 0
                elwindui_custom_controls::CustomTabViewItem { header: "First" TextBlock { text: "First page" } }
                elwindui_custom_controls::CustomTabViewItem { header: "Second" TextBlock { text: "Second page" } }
            }
            elwindui_custom_controls::CustomGridSplitter { Grid::column: 1 }
        }
        Grid {
            height: 240.0
            rows: [GridLength::Star(1.0)]
            columns: [GridLength::Star(1.0)]
            elwindui_docking::DockingControl { root }
        }
    },
}

#[elwindui::component]
impl AppearanceFollowSurface {}

#[elwindui::component(inherits Window)]
struct AppearanceFollowWindow {
    body: view! {
        title: "Appearance follow"
        width: 560.0
        height: 420.0
        content: AppearanceFollowSurface {}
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
        eprintln!("[appearance] observed calls={}", CALLS.get());
    });
    // The fixture observes until the process ends; `main` returns once the window is shown.
    std::mem::forget(subscription);
    eprintln!("[appearance] start");
}
