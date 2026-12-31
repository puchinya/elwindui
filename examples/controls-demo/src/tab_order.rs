//! The "Tab Order" tab: the fixture of `tests/e2e/nested-host-tab-traversal.md` (Issue #342).
//!
//! `S0` and `S5` are self-drawn tab stops around a native TabView. Its first page holds `T1` and a
//! ScrollView with `T2` at the top and `T3` far below; its second page holds `T4`. Every page and
//! the ScrollView content is a nested host. The status line lists the focus events in order.

use elwindui::core::ui::{
    LayoutExt, ListExt, ScrollViewExt, TabViewItemExt, TextBlockExt, UIElementExt,
    VerticalLayoutExt, register_routed_handler,
};
use std::cell::RefCell;
use std::rc::Rc;

/// How many of the latest focus events the status line shows.
const SHOWN_EVENTS: usize = 4;

fn text(value: &str) -> Rc<elwindui::core::ui::TextBlock> {
    let block = elwindui::core::ui::TextBlock::new();
    block.set_text(value);
    block
}

fn vertical(children: Vec<Rc<dyn UIElementExt>>) -> Rc<elwindui::core::ui::VerticalLayout> {
    let layout = elwindui::core::ui::VerticalLayout::new();
    layout.set_spacing(6.0);
    for child in children {
        LayoutExt::children(&*layout).add(child);
    }
    layout
}

/// Appends `<name> got` / `<name> lost` to the status line on every focus event of `stop`.
struct FocusLog {
    status: Rc<elwindui::core::ui::TextBlock>,
    events: RefCell<Vec<String>>,
}

impl FocusLog {
    fn watch(
        self: &Rc<Self>,
        name: &'static str,
        stop: Rc<dyn UIElementExt>,
    ) -> Rc<dyn UIElementExt> {
        for (event, what) in [("on_got_focus", "got"), ("on_lost_focus", "lost")] {
            let log = Rc::clone(self);
            register_routed_handler::<()>(
                &stop.as_ui_element().routed_handlers,
                event,
                Box::new(move |_, _| log.push(format!("{name} {what}"))),
            );
        }
        stop
    }

    fn push(&self, event: String) {
        let mut events = self.events.borrow_mut();
        events.push(event);
        let excess = events.len().saturating_sub(SHOWN_EVENTS);
        events.drain(..excess);
        let shown = events.join(", ");
        drop(events);
        self.status.set_text(&format!("Focus events: {shown}"));
    }

    fn text_box(self: &Rc<Self>, name: &'static str) -> Rc<dyn UIElementExt> {
        let text_box = elwindui::ui::TextBox::new();
        self.watch(name, text_box as Rc<dyn UIElementExt>)
    }

    fn self_drawn(self: &Rc<Self>, name: &'static str) -> Rc<dyn UIElementExt> {
        let stop = vertical(vec![
            text(&format!("{name} (self-drawn)")) as Rc<dyn UIElementExt>
        ]);
        stop.set_tab_stop(true);
        stop.set_background(Some(
            elwindui::core::graphics::Color::rgb(170, 200, 240).into(),
        ));
        self.watch(name, stop as Rc<dyn UIElementExt>)
    }
}

/// Fills `layout` (the tab's `TabOrderPanel`) with the fixture.
pub(crate) fn populate(layout: &dyn LayoutExt) {
    let status = text("Focus events:");
    let log = Rc::new(FocusLog {
        status: Rc::clone(&status),
        events: RefCell::new(Vec::new()),
    });
    let gap = text("(300 px gap; T3 is below it)");
    gap.set_height(300.0);
    let scroll = elwindui::ui::ScrollView::new();
    scroll.set_height(90.0);
    scroll.set_content(vertical(vec![
        text("T2") as Rc<dyn UIElementExt>,
        log.text_box("T2"),
        gap as Rc<dyn UIElementExt>,
        text("T3") as Rc<dyn UIElementExt>,
        log.text_box("T3"),
    ]) as Rc<dyn UIElementExt>);
    let pages = [
        (
            "Page 1",
            vertical(vec![
                text("T1") as Rc<dyn UIElementExt>,
                log.text_box("T1"),
                scroll as Rc<dyn UIElementExt>,
            ]),
        ),
        (
            "Page 2",
            vertical(vec![text("T4") as Rc<dyn UIElementExt>, log.text_box("T4")]),
        ),
    ];
    let tab_view = elwindui::ui::TabView::new();
    tab_view.set_height(240.0);
    for (header, content) in pages {
        let item = elwindui::ui::TabViewItem::new();
        item.set_header(header);
        item.set_content(content as Rc<dyn UIElementExt>);
        tab_view.add(item as Rc<dyn TabViewItemExt>);
    }
    for child in [
        log.self_drawn("S0"),
        log.watch("TabView", tab_view as Rc<dyn UIElementExt>),
        log.self_drawn("S5"),
        status as Rc<dyn UIElementExt>,
    ] {
        layout.children().add(child);
    }
}
