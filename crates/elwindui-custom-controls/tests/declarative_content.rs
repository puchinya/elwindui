#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::base::Size;
use elwindui::core::graphics::{RenderCommand, RenderGroup, RenderTree};
use elwindui::core::ui::{ContentControlExt, TextBlock, UIElementExt, layout_root};
use elwindui_custom_controls::{CustomTabView, CustomTabViewExt, CustomTabViewItemExt};
use std::rc::Rc;

#[component(inherits VerticalLayout)]
struct DeclarativeTabHost {
    body: view! {
        #[id("tabs")]
        let tabs = elwindui_custom_controls::CustomTabView {
            elwindui_custom_controls::CustomTabViewItem {
                header: "Document"
                TextBlock { text: "Page body" }
            }
        };

        tabs
    },
}

#[component]
impl DeclarativeTabHost {}

fn render_commands<'a>(group: &'a RenderGroup, out: &mut Vec<&'a RenderCommand>) {
    out.extend(group.commands.iter());
    for child in &group.children {
        render_commands(child, out);
    }
}

fn rendered_texts(tree: &RenderTree) -> Vec<String> {
    let mut commands = Vec::new();
    render_commands(&tree.root, &mut commands);
    commands
        .into_iter()
        .filter_map(|command| match command {
            RenderCommand::Text { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect()
}

fn subtree_texts(node: &Rc<dyn UIElementExt>, out: &mut Vec<String>) {
    if let Some(text_block) = node.as_any().downcast_ref::<TextBlock>() {
        out.push(text_block.text.borrow().clone());
    }
    for child in node.visual_children() {
        subtree_texts(&child, out);
    }
}

fn contains_identity(root: &Rc<dyn UIElementExt>, target: &Rc<dyn UIElementExt>) -> bool {
    if Rc::ptr_eq(root, target) {
        return true;
    }
    root.visual_children()
        .iter()
        .any(|child| contains_identity(child, target))
}

#[test]
fn declarative_bare_children_preserve_content_and_template_ownership() {
    let host = DeclarativeTabHost::new();
    let tabs = host.tabs();

    let typed_items = <CustomTabView as CustomTabViewExt>::children(&*tabs);
    let list_items = tabs.children().to_vec();
    assert_eq!(typed_items.len(), 1);
    assert_eq!(list_items.len(), 1);

    let authored_item = typed_items[0].clone();
    let authored_item_ext: Rc<dyn CustomTabViewItemExt> = authored_item.clone();
    assert!(Rc::ptr_eq(&list_items[0], &authored_item_ext));
    assert_eq!(authored_item.header(), "Document");

    let page = authored_item.content();
    let page_text = page
        .as_any()
        .downcast_ref::<TextBlock>()
        .expect("the authored page remains a TextBlock")
        .text
        .borrow()
        .clone();
    assert_eq!(page_text, "Page body");

    let item: Rc<dyn UIElementExt> = authored_item.clone();
    let logical_parent = page
        .parent()
        .expect("the page has a logical content parent");
    assert!(Rc::ptr_eq(&logical_parent, &item));

    let tabs_root: Rc<dyn UIElementExt> = tabs;
    layout_root(
        &tabs_root,
        Size {
            width: 360.0,
            height: 180.0,
        },
    );

    // The page is hosted in the presenter's private page wrapper (#350).
    let visual_parent = page
        .visual_parent()
        .and_then(|wrapper| wrapper.visual_parent())
        .expect("the page is mounted into the content presenter");
    assert!(
        visual_parent
            .type_name()
            .contains("CustomTabContentPresenter")
    );

    let mut header_texts = Vec::new();
    subtree_texts(&item, &mut header_texts);
    assert!(header_texts.iter().any(|text| text == "Document"));
    assert!(!header_texts.iter().any(|text| text == "Page body"));

    assert!(!contains_identity(&item, &page));

    let tree = RenderTree::new::<()>(&tabs_root);
    let texts = rendered_texts(&tree);
    assert!(texts.iter().any(|text| text == "Document"));
    assert!(texts.iter().any(|text| text == "Page body"));
}

thread_local! {
    static DECLARED_ADDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DECLARED_CLOSES: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Issue #334: `show_add_button`, `on_add_request` and `on_close_request` are declarative.
#[component(inherits VerticalLayout)]
struct DeclarativeRequestHost {
    body: view! {
        #[id("tabs")]
        let tabs = elwindui_custom_controls::CustomTabView {
            show_add_button: true
            on_add_request: || { DECLARED_ADDS.with(|adds| adds.set(adds.get() + 1)); }
            on_close_request: |index| { DECLARED_CLOSES.with(|closes| closes.borrow_mut().push(index)); }
            elwindui_custom_controls::CustomTabViewItem { header: "A" }
            elwindui_custom_controls::CustomTabViewItem { header: "B" }
        };

        tabs
    },
}

#[component]
impl DeclarativeRequestHost {}

#[test]
fn declarative_add_and_close_requests_reach_the_view_model() {
    use elwindui::core::base::Point;
    use elwindui::core::input::{KeyModifiers, MouseButton, RawPointerEvent, RawPointerEventKind};

    let host = DeclarativeRequestHost::new();
    let tabs = host.tabs();
    assert!(<CustomTabView as CustomTabViewExt>::show_add_button(&*tabs));
    let root: Rc<dyn UIElementExt> = host.clone();
    layout_root(
        &root,
        Size {
            width: 600.0,
            height: 160.0,
        },
    );
    let click = |target: Rc<dyn UIElementExt>| {
        let mut origin = target.arranged_offset().unwrap_or(Point { x: 0.0, y: 0.0 });
        let mut parent = target.visual_parent();
        while let Some(node) = parent {
            let offset = node.arranged_offset().unwrap_or(Point { x: 0.0, y: 0.0 });
            origin.x += offset.x;
            origin.y += offset.y;
            parent = node.visual_parent();
        }
        let position = Point {
            x: origin.x + target.arranged_width().unwrap_or(0.0) / 2.0,
            y: origin.y + target.arranged_height().unwrap_or(0.0) / 2.0,
        };
        let dispatcher = elwindui::core::input::PointerDispatcher::new();
        let focus = elwindui::core::focus::FocusTracker::new();
        for (kind, timestamp_ms) in [
            (RawPointerEventKind::Pressed(MouseButton::Left), 0.0),
            (RawPointerEventKind::Released(MouseButton::Left), 1.0),
        ] {
            dispatcher.handle(
                &root,
                &focus,
                RawPointerEvent {
                    kind,
                    position,
                    screen_position: Some(position),
                    modifiers: KeyModifiers::default(),
                    timestamp_ms,
                },
            );
        }
    };
    click(tabs.add_button().expect("declared add button"));
    let second = <CustomTabView as CustomTabViewExt>::children(&*tabs)[1].clone();
    click(second.close_button());
    assert_eq!(DECLARED_ADDS.with(|adds| adds.get()), 1);
    assert_eq!(DECLARED_CLOSES.with(|closes| closes.borrow().clone()), [1]);
    assert_eq!(
        <CustomTabView as CustomTabViewExt>::children(&*tabs).len(),
        2,
        "requests never edit the list"
    );
}
