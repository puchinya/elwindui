//! The "Popup Hosts" tab: fixtures for context requests across independent visible hosts and for
//! retiring nested content (Issue #157, `tests/e2e/context-menu-popup-surface.md` CMP-29..CMP-34).
//!
//! - Two side-by-side ScrollViews (each content lives in its own nested host) and a target in the
//!   tab's own host, each with a small traced context popup, so a single secondary click can be
//!   checked to move the popup from one host to another.
//! - A TabView whose tabs each carry a popup target, so removing a tab (with the button) while its
//!   popup is open can be checked to close that popup and unmount that tab's content exactly once.
//! - A ScrollView whose content a button replaces A -> B -> C -> ..., so the previous content
//!   (and its open popup) can be checked to retire before the next is attached.
//! - A native button half clipped by a `clip_to_bounds` container (Issue #350,
//!   `tests/e2e/tabview-native-custom.md` CL-01): only its visible half may take clicks.
//!
//! Every popup build/unmount and content unmount is reported through [`crate::rich_popup::trace`].

use crate::rich_popup::trace;
use elwindui::core::ui::{
    ButtonExt, HorizontalLayoutExt, LayoutExt, ListExt, ScrollViewExt, TabViewItemExt,
    TextBlockExt, UIElementExt, VerticalLayoutExt, ViewBuildContext, ViewFactory,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

thread_local! {
    static INSTANCE_COUNTERS: RefCell<HashMap<String, u32>> = RefCell::new(HashMap::new());
}

/// Next instance number for `name` (1-based), so each build / content is traced distinctly.
fn next_instance(name: &str) -> u32 {
    INSTANCE_COUNTERS.with(|counters| {
        let mut counters = counters.borrow_mut();
        let counter = counters.entry(name.to_owned()).or_insert(0);
        *counter += 1;
        *counter
    })
}

fn text(value: &str) -> Rc<elwindui::core::ui::TextBlock> {
    let block = elwindui::core::ui::TextBlock::new();
    block.set_text(value);
    block.set_margin(4.0);
    block
}

fn vertical(children: Vec<Rc<dyn UIElementExt>>) -> Rc<elwindui::core::ui::VerticalLayout> {
    let layout = elwindui::core::ui::VerticalLayout::new();
    layout.set_spacing(4.0);
    for child in children {
        LayoutExt::children(&*layout).add(child);
    }
    layout
}

/// A small popup whose builds and unmounts are traced as `host_popup_build` /
/// `host_popup_unmount` with detail `<name>#<n>`.
fn host_popup(name: &'static str) -> ViewFactory {
    ViewFactory::new(move |_ctx: ViewBuildContext| {
        let id = format!("{name}#{}", next_instance(name));
        trace("host_popup_build", &id);
        let label = text(&format!("Popup {id}"));
        let layout = vertical(vec![label as Rc<dyn UIElementExt>]);
        layout.set_margin(10.0);
        layout.set_background(Some(
            elwindui::core::graphics::Color::rgb(255, 244, 214).into(),
        ));
        let id_for_unmount = id.clone();
        layout.add_unmount_hook(Box::new(move || {
            trace("host_popup_unmount", &id_for_unmount);
        }));
        Some(layout as Rc<dyn UIElementExt>)
    })
}

/// A target text with a traced popup.
fn popup_target(label: &str, name: &'static str) -> Rc<dyn UIElementExt> {
    let target = text(label);
    target.set_margin(8.0);
    target.set_context_popup(Some(host_popup(name)));
    target as Rc<dyn UIElementExt>
}

/// Content whose unmount is traced as `content_unmount <id>`.
fn traced_content(id: String, children: Vec<Rc<dyn UIElementExt>>) -> Rc<dyn UIElementExt> {
    let content = vertical(children);
    content.add_unmount_hook(Box::new(move || trace("content_unmount", &id)));
    content as Rc<dyn UIElementExt>
}

fn scroll_host(content: Rc<dyn UIElementExt>, width: f32, height: f32) -> Rc<dyn UIElementExt> {
    let scroll = elwindui::ui::ScrollView::new();
    scroll.set_width(width);
    scroll.set_height(height);
    scroll.set_content(content);
    scroll as Rc<dyn UIElementExt>
}

fn cross_host_section() -> Vec<Rc<dyn UIElementExt>> {
    let host_a = scroll_host(
        vertical(vec![
            text("Host A (ScrollView)") as Rc<dyn UIElementExt>,
            popup_target("【Host A target】", "A"),
        ]) as Rc<dyn UIElementExt>,
        280.0,
        110.0,
    );
    let host_b = scroll_host(
        vertical(vec![
            text("Host B (ScrollView)") as Rc<dyn UIElementExt>,
            popup_target("【Host B target】", "B"),
            text("[Host B - no menu here]") as Rc<dyn UIElementExt>,
        ]) as Rc<dyn UIElementExt>,
        280.0,
        110.0,
    );
    let row = elwindui::core::ui::HorizontalLayout::new();
    row.set_spacing(16.0);
    LayoutExt::children(&*row).add(host_a);
    LayoutExt::children(&*row).add(host_b);
    vec![
        text("5. Cross-host replacement (each ScrollView content is its own host):")
            as Rc<dyn UIElementExt>,
        row as Rc<dyn UIElementExt>,
        popup_target("【Root target (tab host)】", "R"),
    ]
}

fn tab_removal_section() -> Vec<Rc<dyn UIElementExt>> {
    let tab_view = elwindui::ui::TabView::new();
    tab_view.set_height(140.0);
    for name in ["L1", "L2", "L3", "L4", "L5", "L6"] {
        let item = elwindui::ui::TabViewItem::new();
        item.set_header(&format!("Tab {name}"));
        item.set_content(traced_content(
            name.to_owned(),
            vec![popup_target(&format!("【Tab {name} target】"), name)],
        ));
        tab_view.add(item as Rc<dyn TabViewItemExt>);
    }
    let remove_first = elwindui::ui::Button::new();
    remove_first.set_text("Remove first tab");
    let weak: Weak<elwindui::ui::TabView> = Rc::downgrade(&tab_view);
    remove_first.set_on_click(Box::new(move || {
        let tab_view: Option<Rc<elwindui::ui::TabView>> = weak.upgrade();
        if let Some(tab_view) = tab_view {
            if tab_view.len() > 0 {
                trace("tab_remove_first", "");
                tab_view.remove_at(0);
            }
        }
    }));
    // Native tabs have no close button (Issue #334): this removes the selected tab instead.
    let remove_selected = elwindui::ui::Button::new();
    remove_selected.set_text("Remove selected tab");
    let weak: Weak<elwindui::ui::TabView> = Rc::downgrade(&tab_view);
    remove_selected.set_on_click(Box::new(move || {
        let tab_view: Option<Rc<elwindui::ui::TabView>> = weak.upgrade();
        if let Some(tab_view) = tab_view {
            let index = tab_view.selected_index();
            if index < tab_view.len() {
                trace("tab_remove_selected", &index.to_string());
                tab_view.remove_at(index);
            }
        }
    }));
    vec![
        text("6. Tab removal (press a button while a tab's popup is open):")
            as Rc<dyn UIElementExt>,
        remove_first as Rc<dyn UIElementExt>,
        remove_selected as Rc<dyn UIElementExt>,
        tab_view as Rc<dyn UIElementExt>,
    ]
}

fn replacement_content(cycle: &Cell<usize>) -> Rc<dyn UIElementExt> {
    const NAMES: [&str; 3] = ["SA", "SB", "SC"];
    let name = NAMES[cycle.get() % NAMES.len()];
    cycle.set(cycle.get() + 1);
    let id = format!("{name}#{}", next_instance(name));
    let button = elwindui::ui::Button::new();
    button.set_text(&format!("Content {id} button"));
    let click_id = id.clone();
    button.set_on_click(Box::new(move || trace("content_click", &click_id)));
    traced_content(
        id.clone(),
        vec![
            text(&format!("Content {id}")) as Rc<dyn UIElementExt>,
            popup_target(&format!("【Content {name} target】"), name),
            button as Rc<dyn UIElementExt>,
        ],
    )
}

fn content_replacement_section() -> Vec<Rc<dyn UIElementExt>> {
    let cycle = Rc::new(Cell::new(0usize));
    let scroll = elwindui::ui::ScrollView::new();
    scroll.set_width(420.0);
    scroll.set_height(130.0);
    scroll.set_content(replacement_content(&cycle));
    let replace = elwindui::ui::Button::new();
    replace.set_text("Replace ScrollView content");
    let weak: Weak<elwindui::ui::ScrollView> = Rc::downgrade(&scroll);
    replace.set_on_click(Box::new(move || {
        let scroll: Option<Rc<elwindui::ui::ScrollView>> = weak.upgrade();
        if let Some(scroll) = scroll {
            trace("content_replace", "");
            scroll.set_content(replacement_content(&cycle));
        }
    }));
    vec![
        text("7. Content replacement (A -> B -> C ...):") as Rc<dyn UIElementExt>,
        replace as Rc<dyn UIElementExt>,
        scroll as Rc<dyn UIElementExt>,
    ]
}

/// A 40 px native button in a 20 px `clip_to_bounds` container, above a click counter: a click in
/// the visible top half counts, a click 30 px below the button's top (its clipped half, over the
/// counter line) must not reach the button.
fn clip_probe_section() -> Vec<Rc<dyn UIElementExt>> {
    let counter = text("Clip probe clicks: 0");
    let clicks = Rc::new(Cell::new(0u32));
    let button = elwindui::ui::Button::new();
    button.set_text("Clip probe button");
    button.set_width(220.0);
    button.set_height(40.0);
    let weak_counter: Weak<elwindui::core::ui::TextBlock> = Rc::downgrade(&counter);
    button.set_on_click(Box::new(move || {
        clicks.set(clicks.get() + 1);
        trace("clip_probe_click", &clicks.get().to_string());
        let counter: Option<Rc<elwindui::core::ui::TextBlock>> = weak_counter.upgrade();
        if let Some(counter) = counter {
            counter.set_text(&format!("Clip probe clicks: {}", clicks.get()));
        }
    }));
    let clipper = vertical(vec![button as Rc<dyn UIElementExt>]);
    clipper.set_width(240.0);
    clipper.set_height(20.0);
    clipper.set_clip_to_bounds(Some(true));
    vec![
        text("0. Clip probe (the button below shows only its top 20 px):") as Rc<dyn UIElementExt>,
        clipper as Rc<dyn UIElementExt>,
        counter as Rc<dyn UIElementExt>,
    ]
}

/// Fills `layout` (the tab's `PopupHostsPanel`) with the fixture sections.
pub(crate) fn populate(layout: &dyn LayoutExt) {
    // The clip probe comes first so it is on screen without scrolling (real clicks need it).
    for child in clip_probe_section()
        .into_iter()
        .chain(cross_host_section())
        .chain(tab_removal_section())
        .chain(content_replacement_section())
    {
        layout.children().add(child);
    }
}
