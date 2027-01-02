use elwindui_custom_controls::core::base::{Point, Size};
use elwindui_custom_controls::core::graphics::{
    IconSource, RenderCommand, RenderGroup, RenderTree, SystemIcon,
};
use elwindui_custom_controls::core::input::{
    Key, KeyEventArgs, KeyModifiers, MouseButton, PointerEventArgs, RawPointerEvent,
    RawPointerEventKind, RoutedEventArgs,
};
use elwindui_custom_controls::core::layout::{
    GridLength, GridTrackConstraint, HorizontalAlignment, VerticalAlignment,
};
use elwindui_custom_controls::core::ui::{
    ContentControlExt, Control, ControlExt, Grid, GridExt, LayoutExt, ListExt, Rectangle,
    UIElementExt, dispatch_routed, hit_test, layout_root, unmount_subtree,
};
use elwindui_custom_controls::{
    CloseButtonPresentation, CustomGridSplitter, CustomGridSplitterExt, CustomTabView,
    CustomTabViewExt, CustomTabViewItem, CustomTabViewItemExt, GridResizeBehavior,
    GridResizeDirection, GridSplitterInputKind, GridSplitterResizeCompletedEventArgs,
    TabDragCompleted, TabStripPosition,
};
use std::cell::RefCell;
use std::rc::Rc;

fn pointer(position: Point, button: Option<MouseButton>) -> PointerEventArgs {
    PointerEventArgs {
        position,
        screen_position: Some(position),
        button,
        modifiers: KeyModifiers::default(),
    }
}

fn raw_pointer(kind: RawPointerEventKind, position: Point, timestamp_ms: f64) -> RawPointerEvent {
    RawPointerEvent {
        kind,
        position,
        screen_position: Some(position),
        modifiers: KeyModifiers::default(),
        timestamp_ms,
    }
}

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

fn find_visual(node: &Rc<dyn UIElementExt>, name: &str) -> Option<Rc<dyn UIElementExt>> {
    if node.type_name().contains(name) {
        return Some(node.clone());
    }
    for child in node.visual_children() {
        if let Some(found) = find_visual(&child, name) {
            return Some(found);
        }
    }
    None
}

fn close_icon_is_vector(item: &Rc<CustomTabViewItem>) -> bool {
    let close = item.close_button();
    let close: Rc<dyn UIElementExt> = close;
    find_visual(&close, "IconSourceElement").is_some()
}

/// The selected outline (edges, fill and far-edge rule) inside the item's background layer.
fn item_outline(item: &Rc<CustomTabViewItem>) -> Rc<dyn UIElementExt> {
    item.__template_root()
        .expect("tab item template root")
        .visual_children()
        .into_iter()
        .next()
        .expect("tab item background")
        .visual_children()
        .into_iter()
        .nth(1)
        .expect("tab item outline")
}

fn absolute_offset(node: &Rc<dyn UIElementExt>) -> Point {
    let mut point = node.arranged_offset().unwrap_or(Point { x: 0.0, y: 0.0 });
    let mut current = node.visual_parent();
    while let Some(parent) = current {
        let parent_offset = parent.arranged_offset().unwrap_or(Point { x: 0.0, y: 0.0 });
        point.x += parent_offset.x;
        point.y += parent_offset.y;
        current = parent.visual_parent();
    }
    point
}

#[test]
fn long_tab_title_is_arranged_inside_its_header_before_the_action_slot() {
    let item = CustomTabViewItem::new_item();
    item.set_header("A title much longer than this compact tab".to_string());
    item.measure(Size {
        width: 80.0,
        height: 32.0,
    });
    item.arrange(elwindui_custom_controls::core::base::Rect {
        x: 0.0,
        y: 0.0,
        width: 80.0,
        height: 32.0,
    });
    let root = item.__template_root().expect("header template");
    let title = find_visual(&root, "TextBlock").expect("header title");
    assert_eq!(title.as_text_style_owner().unwrap().font_size(), Some(12.0));
    let close: Rc<dyn UIElementExt> = item.close_button();
    let title_left = absolute_offset(&title).x;
    let title_right = title_left + title.arranged_width().unwrap();
    let close_left = absolute_offset(&close).x;
    // A generic header rect includes the 4 px outline overhang on each side of its logical width.
    assert_eq!(title_left, 4.0 + 8.0);
    assert!(title.arranged_width().unwrap() > 0.0);
    assert!(title_right <= close_left);
    assert!(close_left + close.arranged_width().unwrap() <= 80.0 - 4.0 - 4.0);
}

#[test]
fn native_and_connected_chrome_switch_without_replacing_items_or_pages() {
    let item = CustomTabViewItem::new_item();
    item.set_header("Document".to_string());
    let page = elwindui_custom_controls::core::ui::TextBlock::new();
    item.set_content(page.clone());
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 400.0,
        height: 160.0,
    };
    layout_root(&root, size);
    let page_parent = page.visual_parent().unwrap();
    // 240 px logical width plus the 4 px generic outline overhang on each side.
    assert_eq!(item.arranged_width(), Some(248.0));
    assert_eq!(item.arranged_height(), Some(32.0));
    assert_eq!(
        absolute_offset(&(item.clone() as Rc<dyn UIElementExt>)).y,
        8.0
    );
    assert_eq!(item.close_button().arranged_width(), Some(32.0));
    assert_eq!(item.close_button().arranged_height(), Some(24.0));
    let close = item.close_button();
    let glyph = elwindui_custom_controls::core::visual_tree::find_all::<
        elwindui_custom_controls::core::ui::IconSourceElement,
    >(close.as_ref())
    .into_iter()
    .next()
    .unwrap();
    let close_offset = absolute_offset(&close);
    let glyph_offset = absolute_offset(&glyph);
    assert_eq!(glyph_offset.x - close_offset.x, 8.0);
    assert_eq!(glyph_offset.y - close_offset.y, 4.0);
    assert_eq!(page.arranged_height(), Some(120.0));
    let template = item.__template_root().unwrap();
    let background = template.visual_children()[0].clone();
    let outline = background.visual_children()[1].clone();
    assert_eq!(
        outline.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Visible
    );
    assert_eq!(outline.arranged_height(), Some(32.0));
    assert_eq!(outline.arranged_width(), item.arranged_width());

    view.set_connected_chrome(true);
    layout_root(&root, size);
    assert_eq!(item.arranged_width(), Some(200.0));
    assert_eq!(
        absolute_offset(&(item.clone() as Rc<dyn UIElementExt>)).y,
        0.0
    );
    assert_eq!(item.close_button().arranged_width(), Some(24.0));
    assert_eq!(page.arranged_height(), Some(128.0));
    // The connected outline spans the whole strip so its feet meet the baseline rule.
    assert_eq!(outline.arranged_height(), Some(32.0));
    assert_eq!(outline.arranged_width(), item.arranged_width());

    view.set_connected_chrome(false);
    layout_root(&root, size);
    assert_eq!(item.arranged_width(), Some(248.0));
    assert_eq!(item.close_button().arranged_width(), Some(32.0));
    assert_eq!(page.arranged_height(), Some(120.0));
    assert!(Rc::ptr_eq(&page.visual_parent().unwrap(), &page_parent));
    assert!(std::ptr::eq(
        view.children().to_vec()[0]
            .as_any()
            .downcast_ref::<CustomTabViewItem>()
            .unwrap(),
        item.as_ref()
    ));
}

#[test]
fn selection_change_settles_in_one_layout_pass() {
    let first = CustomTabViewItem::new_item();
    first.set_content(elwindui_custom_controls::core::ui::TextBlock::new());
    let second = CustomTabViewItem::new_item();
    second.set_content(elwindui_custom_controls::core::ui::TextBlock::new());
    let view = CustomTabView::new_view();
    view.set_children(vec![first, second]);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 400.0,
        height: 160.0,
    };
    layout_root(&root, size);
    // Arranging the newly selected page must not invalidate layout from inside arrange, or every
    // selection change (Docking presents a neighbouring tab during a drag) makes the host run a
    // second whole-tree pass.
    struct CountingHost {
        in_layout: std::cell::Cell<bool>,
        during_layout: std::cell::Cell<usize>,
    }
    impl elwindui_custom_controls::core::ui::RelayoutHost for CountingHost {
        fn request_relayout(
            &self,
            _dirty_group_id: u64,
            _kind: elwindui_custom_controls::core::ui::InvalidationKind,
        ) {
            if self.in_layout.get() {
                self.during_layout.set(self.during_layout.get() + 1);
            }
        }
    }
    let host = Rc::new(CountingHost {
        in_layout: std::cell::Cell::new(false),
        during_layout: std::cell::Cell::new(0),
    });
    root.as_ui_element().set_invalidate_host(Some(host.clone()));
    view.set_selected_index(1);
    host.in_layout.set(true);
    layout_root(&root, size);
    host.in_layout.set(false);
    assert_eq!(host.during_layout.get(), 0);
}

#[test]
fn item_moved_from_a_connected_host_to_a_generic_host_resets_its_presentation() {
    let item = CustomTabViewItem::new_item();
    item.set_header("Document".to_string());
    let size = Size {
        width: 400.0,
        height: 160.0,
    };
    let connected = CustomTabView::new_view();
    connected.set_connected_chrome(true);
    connected.set_children(vec![item.clone()]);
    let connected_root: Rc<dyn UIElementExt> = connected.clone();
    layout_root(&connected_root, size);
    assert_eq!(item.arranged_width(), Some(200.0));
    assert_eq!(item.close_button().arranged_width(), Some(24.0));

    connected.set_children(Vec::new());
    layout_root(&connected_root, size);
    let generic = CustomTabView::new_view();
    generic.set_children(vec![item.clone()]);
    let generic_root: Rc<dyn UIElementExt> = generic.clone();
    layout_root(&generic_root, size);
    // Generic: 240 px logical width plus the 4 px outline overhang on each side, 32x24 close.
    assert_eq!(item.arranged_width(), Some(248.0));
    assert_eq!(item.close_button().arranged_width(), Some(32.0));
    assert_eq!(item.close_button().arranged_height(), Some(24.0));

    // A property change after the move keeps the generic presentation.
    item.set_header("Renamed document".to_string());
    layout_root(&generic_root, size);
    assert_eq!(item.arranged_width(), Some(248.0));
    assert_eq!(item.close_button().arranged_width(), Some(32.0));
    let title = find_visual(&item.__template_root().unwrap(), "TextBlock").unwrap();
    assert_eq!(
        absolute_offset(&title).x - absolute_offset(&(item.clone() as Rc<dyn UIElementExt>)).x,
        4.0 + 8.0
    );
}

#[test]
fn tab_view_owns_ordered_items_and_exposes_public_presentation_properties() {
    let first = CustomTabViewItem::new_item();
    first.set_header("first".to_string());
    let second = CustomTabViewItem::new_item();
    second.set_header("second".to_string());

    let view = CustomTabView::new_view();
    view.set_tab_position(TabStripPosition::Bottom);
    view.set_close_button_presentation(CloseButtonPresentation::Always);
    view.set_children(vec![first.clone(), second.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    assert_eq!(view.children().len(), 2);
    assert_eq!(view.children().to_vec()[0].header(), "first");
    assert_eq!(view.tab_position(), TabStripPosition::Bottom);
    assert_eq!(
        view.close_button_presentation(),
        CloseButtonPresentation::Always
    );
    assert!(second.visual_parent().is_some());
    assert!(
        second
            .visual_parent()
            .and_then(|viewport| viewport.visual_parent())
            .is_some_and(|strip| strip.type_name().contains("CustomTabStripPresenter"))
    );

    let replacement = CustomTabViewItem::new_item();
    view.set_children(vec![replacement.clone()]);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert!(first.visual_parent().is_none());
    assert!(second.visual_parent().is_none());
    assert!(replacement.visual_parent().is_some());
}

#[test]
fn compact_tab_metrics_update_the_retained_tab_view_grid() {
    let item = CustomTabViewItem::new_item();
    item.set_header("compact".to_string());
    let view = CustomTabView::new_view();
    view.set_children(vec![item]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    let template = view.__template_root().expect("tab view template root");
    let grid = template
        .as_any()
        .downcast_ref::<Grid>()
        .expect("tab view template root is a Grid");
    assert!(matches!(
        grid.rows.borrow().first(),
        Some(GridLength::Fixed(height)) if (*height - 40.0).abs() < f32::EPSILON
    ));

    view.set_tab_width_mode(elwindui_custom_controls::TabWidthMode::SizeToContent);
    assert!(matches!(
        grid.rows.borrow().first(),
        Some(GridLength::Fixed(height)) if (*height - 40.0).abs() < f32::EPSILON
    ));
}

#[test]
fn compact_tab_widths_follow_content_under_the_normal_width_cap() {
    let short = CustomTabViewItem::new_item();
    short.set_header("A".to_string());
    let medium = CustomTabViewItem::new_item();
    medium.set_header("Medium title".to_string());
    let long = CustomTabViewItem::new_item();
    long.set_header("A much longer document title that reaches the cap".to_string());
    let view = CustomTabView::new_view();
    view.set_connected_chrome(true);
    view.set_children(vec![short.clone(), medium.clone(), long.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 640.0,
        height: 120.0,
    };
    layout_root(&root, size);
    let normal_widths = [
        short.arranged_width().expect("short normal tab width"),
        medium.arranged_width().expect("medium normal tab width"),
        long.arranged_width().expect("long normal tab width"),
    ];
    let normal_height = short.arranged_height().expect("normal tab height");
    assert!(
        normal_widths
            .iter()
            .all(|width| (*width - 200.0).abs() < 0.01)
    );

    view.set_tab_width_mode(elwindui_custom_controls::TabWidthMode::SizeToContent);
    layout_root(&root, size);
    let compact_widths = [
        short.arranged_width().expect("short compact tab width"),
        medium.arranged_width().expect("medium compact tab width"),
        long.arranged_width().expect("long compact tab width"),
    ];
    assert!(compact_widths[0] < compact_widths[1]);
    assert!(compact_widths[0] < compact_widths[2]);
    assert!(compact_widths.iter().all(|width| *width <= 200.0));
    assert!(
        compact_widths[1] >= 60.0,
        "compact tab width must retain a readable title, got {}",
        compact_widths[1]
    );
    assert_eq!(short.arranged_height(), Some(normal_height));
    let texts = rendered_texts(&RenderTree::new::<()>(&root));
    assert!(texts.iter().any(|text| text == "Medium title"));
}

#[test]
fn bottom_single_item_collapses_the_tab_strip_and_keeps_full_content_height() {
    let item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_tab_position(TabStripPosition::Bottom);
    view.set_children(vec![item]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 640.0,
            height: 200.0,
        },
    );

    let template = view.__template_root().expect("tab view template root");
    let grid = template
        .as_any()
        .downcast_ref::<Grid>()
        .expect("tab view template root is a Grid");
    assert_eq!(
        grid.rows.borrow().as_slice(),
        &[GridLength::Star(1.0), GridLength::Fixed(0.0)]
    );

    let children = template.visual_children();
    assert_eq!(children[0].as_ui_element().arranged_height(), Some(0.0));
    assert_eq!(children[1].as_ui_element().arranged_height(), Some(200.0));
}

#[test]
fn tab_strip_uses_reference_leading_baseline_and_header_inset() {
    let item = CustomTabViewItem::new_item();
    item.set_header("Document".to_string());
    let view = CustomTabView::new_view();
    view.set_connected_chrome(true);
    view.set_tab_width_mode(elwindui_custom_controls::TabWidthMode::SizeToContent);
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 640.0,
            height: 120.0,
        },
    );

    let template = view.__template_root().expect("tab view template root");
    let tab_strip_host = template
        .visual_children()
        .into_iter()
        .next()
        .expect("tab strip host");
    let tab_strip_host = tab_strip_host
        .as_any()
        .downcast_ref::<Grid>()
        .expect("tab strip host is a Grid");
    assert_eq!(
        tab_strip_host.columns.borrow().as_slice(),
        &[GridLength::Fixed(9.0), GridLength::Star(1.0),]
    );

    let item_visual: Rc<dyn UIElementExt> = item.clone();
    let item_offset = absolute_offset(&item_visual);
    assert!((item_offset.x - 9.0).abs() < 0.01);
}

#[test]
fn mounted_public_controls_release_after_external_owners_drop() {
    let item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let splitter = CustomGridSplitter::new_splitter();
    let root: Rc<dyn UIElementExt> = view.clone();
    let splitter_root: Rc<dyn UIElementExt> = splitter.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    layout_root(
        &splitter_root,
        Size {
            width: 240.0,
            height: 6.0,
        },
    );

    let item_weak = Rc::downgrade(&item);
    let view_weak = Rc::downgrade(&view);
    let splitter_weak = Rc::downgrade(&splitter);
    unmount_subtree(&root);
    unmount_subtree(&splitter_root);
    drop(root);
    drop(splitter_root);
    drop(item);
    drop(view);
    drop(splitter);

    assert!(item_weak.upgrade().is_none());
    assert!(view_weak.upgrade().is_none());
    assert!(splitter_weak.upgrade().is_none());
}

#[test]
fn typed_children_list_surface_preserves_order_and_detaches_removed_items() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    let list: &dyn ListExt<dyn CustomTabViewItemExt> = view.children();
    let first_ext: Rc<dyn CustomTabViewItemExt> = first.clone();
    let second_ext: Rc<dyn CustomTabViewItemExt> = second.clone();

    list.add(first_ext.clone());
    list.add(second_ext.clone());
    assert_eq!(list.len(), 2);
    assert!(Rc::ptr_eq(&list.to_vec()[0], &first_ext));
    assert!(Rc::ptr_eq(&list.to_vec()[1], &second_ext));

    assert!(list.remove(&first_ext));
    assert_eq!(list.len(), 1);
    assert!(Rc::ptr_eq(&list.to_vec()[0], &second_ext));
}

#[test]
fn selected_index_is_two_way_and_equal_selection_is_a_noop() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![first, second]);

    let changes = Rc::new(RefCell::new(Vec::new()));
    let changes_for_callback = changes.clone();
    view.set_on_selected_index_changed(move |index| {
        changes_for_callback.borrow_mut().push(index);
    });

    assert!(view.select_index(1));
    assert!(!view.select_index(1));
    view.select_index(0);
    assert_eq!(view.selected_index(), 0);
    assert_eq!(&*changes.borrow(), &[1, 0]);
}

#[test]
fn close_request_is_gated_without_removing_the_item() {
    let closeable = CustomTabViewItem::new_item();
    let protected = CustomTabViewItem::new_item();
    protected.set_closable(false);
    let view = CustomTabView::new_view();
    view.set_children(vec![closeable, protected]);

    let requests = Rc::new(RefCell::new(Vec::new()));
    let requests_for_callback = requests.clone();
    view.set_on_close_requested(move |request| {
        requests_for_callback.borrow_mut().push(request.index);
    });

    assert!(view.request_close(0));
    assert!(!view.request_close(1));
    assert_eq!(&*requests.borrow(), &[0]);
    assert_eq!(view.children().len(), 2);
}

#[test]
fn tab_pointer_sequence_emits_drag_payloads_and_cancel() {
    let item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    let completed = Rc::new(RefCell::new(Vec::<TabDragCompleted>::new()));
    let completed_for_callback = completed.clone();
    view.set_on_tab_drag_completed(Box::new(move |payload| {
        completed_for_callback.borrow_mut().push(payload);
    }));

    let target: Rc<dyn UIElementExt> = item.clone();
    assert!(
        target
            .visual_parent()
            .and_then(|viewport| viewport.visual_parent())
            .is_some_and(|strip| strip.type_name().contains("CustomTabStripPresenter"))
    );
    let args = RoutedEventArgs::default();
    let press = pointer(Point { x: 1.0, y: 2.0 }, Some(MouseButton::Left));
    dispatch_routed(&target, "on_pointer_pressed", &press, &args);
    let moved = pointer(Point { x: 6.0, y: 2.0 }, None);
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &moved,
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_released",
        &pointer(Point { x: 8.0, y: 2.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    assert_eq!(completed.borrow().len(), 1);
    assert!(!completed.borrow()[0].canceled);

    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &press,
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 6.0, y: 2.0 }, None),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_canceled",
        &pointer(Point { x: 2.0, y: 3.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(completed.borrow().len(), 2);
    assert!(completed.borrow()[1].canceled);
}

#[test]
fn close_pointer_sequence_never_selects_the_tab() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_close_button_presentation(CloseButtonPresentation::Always);
    view.set_children(vec![first.clone(), second.clone()]);

    let selection = Rc::new(RefCell::new(Vec::new()));
    let selection_for_callback = selection.clone();
    view.set_on_selected_index_change(Box::new(move |index| {
        selection_for_callback.borrow_mut().push(index);
    }));
    let close_requests = Rc::new(RefCell::new(Vec::new()));
    let close_requests_for_callback = close_requests.clone();
    view.set_on_close_request(Box::new(move |index| {
        close_requests_for_callback.borrow_mut().push(index);
    }));

    let size = Size {
        width: 240.0,
        height: 120.0,
    };
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(&root, size);
    let close: Rc<dyn UIElementExt> = second.close_button();
    let close_origin = absolute_offset(&close);
    let close_point = Point {
        x: close_origin.x + close.arranged_width().unwrap_or(20.0) / 2.0,
        y: close_origin.y + close.arranged_height().unwrap_or(32.0) / 2.0,
    };
    assert!(
        hit_test(&root, close_point).is_some(),
        "close={close_point:?} close_origin={close_origin:?} close_size=({:?}, {:?}) item_offset={:?} item_size=({:?}, {:?})",
        close.arranged_width(),
        close.arranged_height(),
        second.arranged_offset(),
        second.arranged_width(),
        second.arranged_height(),
    );
    let dispatcher = elwindui_custom_controls::core::input::PointerDispatcher::new();
    let focus = elwindui_custom_controls::core::focus::FocusTracker::new();
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Pressed(MouseButton::Left),
            close_point,
            0.0,
        ),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Released(MouseButton::Left),
            close_point,
            1.0,
        ),
    );

    assert_eq!(&*close_requests.borrow(), &[1]);
    assert_eq!(view.selected_index(), 0);
    assert!(selection.borrow().is_empty());
    assert_eq!(view.children().len(), 2);
    let _ = first;
}

#[test]
fn close_pointer_release_outside_does_not_request_close_or_select() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_close_button_presentation(CloseButtonPresentation::Always);
    view.set_children(vec![first, second.clone()]);

    let selection = Rc::new(RefCell::new(Vec::new()));
    let selection_for_callback = selection.clone();
    view.set_on_selected_index_change(Box::new(move |index| {
        selection_for_callback.borrow_mut().push(index);
    }));
    let close_requests = Rc::new(RefCell::new(Vec::new()));
    let close_requests_for_callback = close_requests.clone();
    view.set_on_close_request(Box::new(move |index| {
        close_requests_for_callback.borrow_mut().push(index);
    }));

    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let close: Rc<dyn UIElementExt> = second.close_button();
    let close_origin = absolute_offset(&close);
    let close_point = Point {
        x: close_origin.x + close.arranged_width().unwrap_or(20.0) / 2.0,
        y: close_origin.y + close.arranged_height().unwrap_or(32.0) / 2.0,
    };
    let outside = Point { x: 400.0, y: 160.0 };
    assert!(hit_test(&root, close_point).is_some());

    let dispatcher = elwindui_custom_controls::core::input::PointerDispatcher::new();
    let focus = elwindui_custom_controls::core::focus::FocusTracker::new();
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Pressed(MouseButton::Left),
            close_point,
            0.0,
        ),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(RawPointerEventKind::Moved, outside, 1.0),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Released(MouseButton::Left),
            outside,
            2.0,
        ),
    );

    assert!(close_requests.borrow().is_empty());
    assert_eq!(view.selected_index(), 0);
    assert!(selection.borrow().is_empty());
    assert_eq!(view.children().len(), 2);

    // A completion event after the captured release must be harmless.
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Released(MouseButton::Left),
            outside,
            3.0,
        ),
    );
    assert!(close_requests.borrow().is_empty());
    assert!(selection.borrow().is_empty());
}

#[test]
fn close_pointer_canceled_does_not_request_close_or_select() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_close_button_presentation(CloseButtonPresentation::Always);
    view.set_children(vec![first, second.clone()]);

    let selection = Rc::new(RefCell::new(Vec::new()));
    let selection_for_callback = selection.clone();
    view.set_on_selected_index_change(Box::new(move |index| {
        selection_for_callback.borrow_mut().push(index);
    }));
    let close_requests = Rc::new(RefCell::new(Vec::new()));
    let close_requests_for_callback = close_requests.clone();
    view.set_on_close_request(Box::new(move |index| {
        close_requests_for_callback.borrow_mut().push(index);
    }));

    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let close: Rc<dyn UIElementExt> = second.close_button();
    let close_origin = absolute_offset(&close);
    let close_point = Point {
        x: close_origin.x + close.arranged_width().unwrap_or(20.0) / 2.0,
        y: close_origin.y + close.arranged_height().unwrap_or(32.0) / 2.0,
    };
    assert!(hit_test(&root, close_point).is_some());

    let dispatcher = elwindui_custom_controls::core::input::PointerDispatcher::new();
    let focus = elwindui_custom_controls::core::focus::FocusTracker::new();
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Pressed(MouseButton::Left),
            close_point,
            0.0,
        ),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Canceled,
            Point { x: 400.0, y: 160.0 },
            1.0,
        ),
    );

    assert!(close_requests.borrow().is_empty());
    assert_eq!(view.selected_index(), 0);
    assert!(selection.borrow().is_empty());

    // Repeated cancellation after the gesture has been cleared is a no-op.
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Canceled,
            Point { x: 400.0, y: 160.0 },
            2.0,
        ),
    );
    assert!(close_requests.borrow().is_empty());
    assert!(selection.borrow().is_empty());
}

#[test]
fn pointer_over_hover_changes_close_template_without_width_jitter() {
    let item = CustomTabViewItem::new_item();
    item.set_header("hover".to_string());
    let view = CustomTabView::new_view();
    view.set_close_button_presentation(CloseButtonPresentation::OnPointerOver);
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let item_measure_before = item.measured_size();
    let item_arranged_before = (
        item.arranged_width(),
        item.arranged_height(),
        item.arranged_offset(),
    );
    let close: Rc<dyn UIElementExt> = item.close_button();
    let close_measure_before = close.measured_size();
    let close_arranged_before = (
        close.arranged_width(),
        close.arranged_height(),
        close.arranged_offset(),
    );
    assert!(!close_icon_is_vector(&item));

    let target: Rc<dyn UIElementExt> = item.clone();
    let args = pointer(Point { x: 1.0, y: 1.0 }, None);
    dispatch_routed(
        &target,
        "on_pointer_entered",
        &args,
        &RoutedEventArgs::default(),
    );
    assert_eq!(item.measured_size(), item_measure_before);
    assert_eq!(
        (
            item.arranged_width(),
            item.arranged_height(),
            item.arranged_offset()
        ),
        item_arranged_before
    );
    assert_eq!(close.measured_size(), close_measure_before);
    assert_eq!(
        (
            close.arranged_width(),
            close.arranged_height(),
            close.arranged_offset()
        ),
        close_arranged_before
    );
    assert!(close_icon_is_vector(&item));
    dispatch_routed(
        &target,
        "on_pointer_exited",
        &args,
        &RoutedEventArgs::default(),
    );
    assert_eq!(item.measured_size(), item_measure_before);
    assert_eq!(
        (
            item.arranged_width(),
            item.arranged_height(),
            item.arranged_offset()
        ),
        item_arranged_before
    );
    assert_eq!(close.measured_size(), close_measure_before);
    assert_eq!(
        (
            close.arranged_width(),
            close.arranged_height(),
            close.arranged_offset()
        ),
        close_arranged_before
    );
    assert!(!close_icon_is_vector(&item));
}

#[test]
fn collapsing_close_slot_from_hover_presentation_invalidates_measure() {
    let item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_close_button_presentation(CloseButtonPresentation::OnPointerOver);
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert!(item.measured_size().is_some());
    let close: Rc<dyn UIElementExt> = item.close_button();
    let slot = close
        .visual_children()
        .into_iter()
        .next()
        .expect("close button slot is not mounted");
    assert!(slot.measured_size().is_some());

    view.set_close_button_presentation(CloseButtonPresentation::Never);

    assert!(
        slot.measured_size().is_none(),
        "collapsing the close slot must retain the slot's measure invalidation"
    );
    assert_eq!(
        slot.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Collapsed
    );
}

#[test]
fn drag_started_callback_removing_item_only_cancels() {
    let item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let events = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let events_for_completed = events.clone();
    view.set_on_tab_drag_completed(Box::new(move |payload| {
        if payload.canceled {
            events_for_completed
                .borrow_mut()
                .push("completed(canceled=true)");
        } else {
            events_for_completed
                .borrow_mut()
                .push("completed(canceled=false)");
        }
    }));
    let weak_view = Rc::downgrade(&view);
    let events_for_started = events.clone();
    view.set_on_tab_drag_started(Box::new(move |_| {
        events_for_started.borrow_mut().push("started");
        weak_view
            .upgrade()
            .expect("view alive during callback")
            .set_children(Vec::new());
    }));

    let target: Rc<dyn UIElementExt> = item;
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 1.0, y: 1.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 8.0, y: 1.0 }, None),
        &RoutedEventArgs::default(),
    );

    assert_eq!(&*events.borrow(), &["started", "completed(canceled=true)"]);
    dispatch_routed(
        &target,
        "on_pointer_released",
        &pointer(Point { x: 8.0, y: 1.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    assert_eq!(&*events.borrow(), &["started", "completed(canceled=true)"]);
}

#[test]
fn drag_started_callback_reorder_refreshes_moved_index() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone(), second.clone()]);
    let size = Size {
        width: 240.0,
        height: 120.0,
    };
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(&root, size);
    let started = Rc::new(RefCell::new(Vec::new()));
    let moved = Rc::new(RefCell::new(Vec::new()));
    let started_for_callback = started.clone();
    let weak_view = Rc::downgrade(&view);
    let first_for_callback = first.clone();
    let second_for_callback = second.clone();
    view.set_on_tab_drag_started(Box::new(move |payload| {
        started_for_callback.borrow_mut().push(payload.index);
        weak_view
            .upgrade()
            .expect("view alive during callback")
            .set_children(vec![
                second_for_callback.clone(),
                first_for_callback.clone(),
            ]);
    }));
    let moved_for_callback = moved.clone();
    view.set_on_tab_drag_moved(Box::new(move |payload| {
        moved_for_callback.borrow_mut().push(payload.index);
    }));

    let target: Rc<dyn UIElementExt> = first;
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 1.0, y: 1.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 8.0, y: 1.0 }, None),
        &RoutedEventArgs::default(),
    );

    assert_eq!(&*started.borrow(), &[0]);
    assert_eq!(&*moved.borrow(), &[1]);
}

#[test]
fn canceled_completion_reconciliation_restarts_from_reentrant_children() {
    let first = CustomTabViewItem::new_item();
    let replacement = CustomTabViewItem::new_item();
    let final_item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let completion_count = Rc::new(RefCell::new(0));
    let completion_count_for_callback = completion_count.clone();
    let weak_view = Rc::downgrade(&view);
    let final_for_callback = final_item.clone();
    view.set_on_tab_drag_completed(Box::new(move |payload| {
        if payload.canceled {
            *completion_count_for_callback.borrow_mut() += 1;
            weak_view
                .upgrade()
                .expect("view alive during callback")
                .set_children(vec![final_for_callback.clone()]);
        }
    }));

    let target: Rc<dyn UIElementExt> = first.clone();
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 1.0, y: 1.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 8.0, y: 1.0 }, None),
        &RoutedEventArgs::default(),
    );
    view.set_children(vec![replacement.clone()]);

    assert_eq!(*completion_count.borrow(), 1);
    assert_eq!(view.children().len(), 1);
    assert!(Rc::ptr_eq(
        &view.children().to_vec()[0],
        &(final_item.clone() as Rc<dyn CustomTabViewItemExt>)
    ));
    assert!(first.visual_parent().is_none());
    assert!(replacement.visual_parent().is_none());
    assert!(
        final_item
            .visual_parent()
            .and_then(|viewport| viewport.visual_parent())
            .is_some_and(|strip| strip.type_name().contains("CustomTabStripPresenter"))
    );
}

#[test]
fn removing_a_tab_during_drag_cancels_the_gesture() {
    let item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let completed = Rc::new(RefCell::new(Vec::<TabDragCompleted>::new()));
    let completed_for_callback = completed.clone();
    view.set_on_tab_drag_completed(Box::new(move |payload| {
        completed_for_callback.borrow_mut().push(payload);
    }));

    let target: Rc<dyn UIElementExt> = item;
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 1.0, y: 1.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 8.0, y: 1.0 }, None),
        &RoutedEventArgs::default(),
    );
    view.set_children(Vec::new());
    assert_eq!(completed.borrow().len(), 1);
    assert!(completed.borrow()[0].canceled);
}

#[test]
fn a_forwarded_gesture_stays_with_its_item_when_an_earlier_one_leaves() {
    use elwindui_custom_controls::TabItemPointerEvent;
    let items: Vec<_> = (0..3).map(|_| CustomTabViewItem::new_item()).collect();
    let view = CustomTabView::new_view();
    view.set_children(items.clone());
    view.set_selected_index(1);
    let completed = Rc::new(RefCell::new(Vec::<TabDragCompleted>::new()));
    let completed_for_callback = completed.clone();
    view.set_on_tab_drag_completed(Box::new(move |payload| {
        completed_for_callback.borrow_mut().push(payload);
    }));
    let left = Some(MouseButton::Left);
    let at = |x, button| pointer(Point { x, y: 1.0 }, button);
    view.forward_selected_item_pointer_event(TabItemPointerEvent::Pressed(at(1.0, left)));
    view.forward_selected_item_pointer_event(TabItemPointerEvent::Moved(at(9.0, None)));
    view.set_children(items[1..].to_vec());
    view.forward_selected_item_pointer_event(TabItemPointerEvent::Released(at(9.0, left)));
    let completed = completed.borrow();
    assert_eq!(completed.len(), 1);
    assert_eq!((completed[0].index, completed[0].canceled), (0, false));
}

#[test]
fn tab_icon_realization_uses_core_icon_source_element() {
    let item = CustomTabViewItem::new_item();
    item.set_icon(Some(IconSource::System(SystemIcon::Add)));
    let icon = item.realize_icon().expect("icon source should realize");
    assert!(icon.type_name().contains("IconSourceElement"));
}

#[test]
fn tab_header_render_tree_is_composed_from_standard_visuals() {
    let item = CustomTabViewItem::new_item();
    item.set_header("document".to_string());
    item.set_icon(Some(IconSource::System(SystemIcon::Add)));
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    assert!(find_visual(&root, "CustomTabStripPresenter").is_some());
    assert!(find_visual(&root, "IconSourceElement").is_some());
    assert!(find_visual(&root, "TextBlock").is_some());
    assert!(find_visual(&root, "Rectangle").is_some());
    let texts = rendered_texts(&RenderTree::new::<()>(&root));
    assert!(texts.iter().any(|text| text == "document"));
    assert!(close_icon_is_vector(&item));
}

#[test]
fn tab_insertion_uses_retained_unequal_header_midpoints_and_boundaries() {
    let items: Vec<_> = ["A", "A rather longer title", "C"]
        .iter()
        .map(|title| {
            let item = CustomTabViewItem::new_item();
            item.set_header((*title).to_string());
            item
        })
        .collect();
    let view = CustomTabView::new_view();
    view.set_connected_chrome(true);
    view.set_tab_width_mode(elwindui_custom_controls::TabWidthMode::SizeToContent);
    view.set_children(items.clone());
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 450.0,
            height: 120.0,
        },
    );

    let widths: Vec<_> = items
        .iter()
        .map(|item| item.arranged_width().unwrap())
        .collect();
    assert!(widths[1] > widths[0] + 20.0, "{widths:?}");
    let index = |x| view.tab_insertion_index_at(Point { x, y: 16.0 });
    for (at, item) in items.iter().enumerate() {
        let item: Rc<dyn UIElementExt> = item.clone();
        let start = root_x(&item);
        let middle = start + widths[at] * 0.5;
        assert_eq!(index(middle - 1.0), Some(at));
        assert_eq!(index(middle + 1.0), Some(at + 1));
        let edge = |at| view.tab_insertion_boundary(at).unwrap().x;
        assert!((edge(at) - start).abs() <= 4.0, "{at}");
        assert!((edge(at + 1) - start - widths[at]).abs() <= 4.0, "{at}");
    }
    assert_eq!(
        view.tab_insertion_index_at(Point { x: 150.0, y: 60.0 }),
        None
    );
}

/// Left edge of an arranged element in its root.
fn root_x(element: &Rc<dyn UIElementExt>) -> f32 {
    let mut x = 0.0;
    let mut current = Some(element.clone());
    while let Some(element) = current {
        x += element.arranged_offset().unwrap().x;
        current = element.visual_parent();
    }
    x
}

#[test]
fn compact_and_empty_tab_strips_share_the_retained_geometry_path() {
    let first = CustomTabViewItem::new_item();
    first.set_header("compact".to_string());
    let view = CustomTabView::new_view();
    view.set_connected_chrome(true);
    view.set_tab_width_mode(elwindui_custom_controls::TabWidthMode::SizeToContent);
    view.set_children(vec![first]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(
        view.tab_insertion_index_at(Point { x: 12.0, y: 14.0 }),
        Some(0)
    );
    assert_eq!(
        view.tab_insertion_index_at(Point { x: 121.0, y: 14.0 }),
        Some(1)
    );

    view.set_children(Vec::new());
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(
        view.tab_insertion_index_at(Point { x: 20.0, y: 14.0 }),
        Some(0)
    );
    assert_eq!(view.tab_insertion_boundary(0).map(|rect| rect.x), Some(9.0));
}

#[test]
fn native_tab_insertion_geometry_includes_top_inset_and_bottom_strip_offset() {
    for position in [TabStripPosition::Top, TabStripPosition::Bottom] {
        let view = CustomTabView::new_view();
        view.set_tab_strip_position(position);
        let items = (0..2)
            .map(|index| {
                let item = CustomTabViewItem::new_item();
                item.set_header(format!("item-{index}"));
                item
            })
            .collect();
        view.set_children(items);
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(
            &root,
            Size {
                width: 300.0,
                height: 160.0,
            },
        );
        let boundary = view
            .tab_insertion_boundary(0)
            .expect("mounted strip boundary");
        let expected_y = if position == TabStripPosition::Top {
            8.0
        } else {
            120.0
        };
        assert_eq!(boundary.y, expected_y);
        assert_eq!(boundary.height, 32.0);
        assert_eq!(
            view.tab_insertion_index_at(Point {
                x: 20.0,
                y: expected_y + 16.0
            }),
            Some(0)
        );
        assert_eq!(
            view.tab_insertion_index_at(Point {
                x: 20.0,
                y: expected_y - 1.0
            }),
            None
        );
        assert_eq!(
            view.tab_insertion_index_at(Point {
                x: 20.0,
                y: expected_y + 33.0
            }),
            None
        );
    }
}

#[test]
fn header_and_icon_property_changes_resync_the_template_subtree() {
    let item = CustomTabViewItem::new_item();
    item.set_header("a".to_string());
    let view = CustomTabView::new_view();
    view.set_tab_width_mode(elwindui_custom_controls::TabWidthMode::SizeToContent);
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let width_a = item.arranged_width().expect("initial tab width");

    item.set_header("a much longer header".to_string());
    item.set_icon(Some(IconSource::System(SystemIcon::Add)));
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let width_b = item.arranged_width().expect("updated tab width");
    assert!(width_b > width_a);
    assert!(
        rendered_texts(&RenderTree::new::<()>(&root))
            .iter()
            .any(|text| text == "a much longer header")
    );
    let icon = find_visual(&root, "IconSourceElement").expect("template icon");
    assert_eq!(
        icon.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Visible
    );

    item.set_icon(None);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(
        icon.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Collapsed
    );
}

#[test]
fn selected_outline_moves_without_recreating_header_items() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone(), second.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let first_indicator = item_outline(&first);
    let second_indicator = item_outline(&second);
    assert_eq!(
        first_indicator.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Visible
    );
    assert_eq!(
        second_indicator.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Collapsed
    );

    view.select_index(1);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(
        first_indicator.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Collapsed
    );
    assert_eq!(
        second_indicator.visibility(),
        elwindui_custom_controls::core::layout::Visibility::Visible
    );
    assert!(first.visual_parent().is_some());
    assert!(second.visual_parent().is_some());
}

#[test]
fn tab_item_header_and_outline_follow_strip_position() {
    let item = CustomTabViewItem::new_item();
    item.set_header("document".to_string());
    let second = CustomTabViewItem::new_item();
    second.set_header("another document".to_string());
    let view = CustomTabView::new_view();
    view.set_connected_chrome(true);
    view.set_children(vec![item.clone(), second]);
    let root: Rc<dyn UIElementExt> = view.clone();

    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let header = item
        .__template_root()
        .expect("header template")
        .visual_children()
        .into_iter()
        .nth(1)
        .expect("header row");
    let outline = item_outline(&item);
    let outline_top = |outline: &Rc<dyn UIElementExt>| {
        absolute_offset(outline).y - absolute_offset(&(item.clone() as Rc<dyn UIElementExt>)).y
    };
    // The 30 px header sits at the strip's far edge; the outline spans the whole 32 px item.
    assert_eq!(header.arranged_offset().expect("header offset").y, 0.0);
    assert_eq!(header.arranged_height(), Some(30.0));
    assert_eq!(outline_top(&outline), 0.0);
    assert_eq!(outline.arranged_height(), Some(32.0));

    view.set_tab_position(TabStripPosition::Bottom);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(outline_top(&outline), 0.0);
    assert_eq!(outline.arranged_height(), Some(32.0));
    assert_eq!(header.arranged_offset().expect("header offset").y, 2.0);
    assert_eq!(header.arranged_height(), Some(30.0));
}

/// Whether a tab page is shown: its private page wrapper takes part in layout. Unselected pages
/// stay attached but their wrapper is collapsed (#350).
fn page_shown(content: &Rc<dyn UIElementExt>) -> bool {
    content
        .visual_parent()
        .is_some_and(|wrapper| wrapper.participates_in_layout())
}

fn page_presenter(content: &Rc<dyn UIElementExt>) -> Option<Rc<dyn UIElementExt>> {
    content.visual_parent()?.visual_parent()
}

#[test]
fn content_control_item_owns_one_logical_content_element() {
    let item = CustomTabViewItem::new_item();
    let content = elwindui_custom_controls::core::ui::TextBlock::new();
    item.set_content(content.clone());
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let content: Rc<dyn UIElementExt> = content;
    assert!(
        page_presenter(&content)
            .is_some_and(|parent| parent.type_name().contains("CustomTabContentPresenter"))
    );
}

#[test]
fn content_replacement_detaches_old_visual_before_attaching_new_visual() {
    let item = CustomTabViewItem::new_item();
    let old_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let new_content = elwindui_custom_controls::core::ui::TextBlock::new();
    item.set_content(old_content.clone());
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let old_dyn: Rc<dyn UIElementExt> = old_content.clone();
    assert!(
        page_presenter(&old_dyn)
            .is_some_and(|parent| parent.type_name().contains("CustomTabContentPresenter"))
    );
    // The page wrapper is retained across a content replacement.
    let presenter = old_content.visual_parent().expect("page wrapper");

    item.set_content(new_content.clone());
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    assert!(old_content.visual_parent().is_none());
    assert!(
        new_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &presenter))
    );
}

#[test]
fn hidden_content_replacement_resets_only_the_replaced_page_geometry() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let third = CustomTabViewItem::new_item();
    let first_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let old_hidden_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let third_content = elwindui_custom_controls::core::ui::TextBlock::new();
    first.set_content(first_content.clone());
    second.set_content(old_hidden_content.clone());
    third.set_content(third_content.clone());

    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone(), second.clone(), third.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 240.0,
        height: 120.0,
    };
    layout_root(&root, size);
    let presenter = old_hidden_content
        .visual_parent()
        .expect("hidden content presenter");
    let first_parent = first_content.visual_parent().expect("first content parent");
    let third_parent = third_content.visual_parent().expect("third content parent");
    assert!(!page_shown(
        &(old_hidden_content.clone() as Rc<dyn UIElementExt>)
    ));

    let replacement = elwindui_custom_controls::core::ui::TextBlock::new();
    second.set_content(replacement.clone());
    layout_root(&root, size);

    assert!(old_hidden_content.visual_parent().is_none());
    assert!(
        replacement
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &presenter))
    );
    assert!(!page_shown(&(replacement.clone() as Rc<dyn UIElementExt>)));
    assert!(
        first_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &first_parent))
    );
    assert!(
        third_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &third_parent))
    );
}

#[test]
fn selected_content_replacement_is_arranged_full_without_rebuilding_other_pages() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let first_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let old_selected_content = elwindui_custom_controls::core::ui::TextBlock::new();
    first.set_content(first_content.clone());
    second.set_content(old_selected_content.clone());

    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone(), second.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 240.0,
        height: 120.0,
    };
    layout_root(&root, size);
    let presenter = old_selected_content
        .visual_parent()
        .expect("selected content presenter");
    let first_parent = first_content.visual_parent().expect("first content parent");

    assert!(view.select_index(1));
    layout_root(&root, size);
    let replacement = elwindui_custom_controls::core::ui::TextBlock::new();
    second.set_content(replacement.clone());
    layout_root(&root, size);

    assert_eq!(view.selected_index(), 1);
    assert!(old_selected_content.visual_parent().is_none());
    assert!(
        replacement
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &presenter))
    );
    assert_eq!(replacement.arranged_width(), Some(240.0));
    assert_eq!(replacement.arranged_height(), Some(80.0));
    assert!(
        first_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &first_parent))
    );
}

#[test]
fn content_presenter_preserves_item_indices_when_a_tab_has_no_content() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let second_content = elwindui_custom_controls::core::ui::TextBlock::new();
    second.set_content(second_content.clone());
    let view = CustomTabView::new_view();
    view.set_children(vec![first, second]);
    view.set_selected_index(1);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    assert_eq!(second_content.arranged_width(), Some(240.0));
    assert_eq!(second_content.arranged_height(), Some(80.0));
}

#[test]
fn removing_item_detaches_header_and_content_without_destroying_external_content() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let first_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let second_content = elwindui_custom_controls::core::ui::TextBlock::new();
    first.set_content(first_content.clone());
    second.set_content(second_content.clone());
    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone(), second.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert!(first.visual_parent().is_some());
    assert!(first_content.visual_parent().is_some());

    let removed = view.remove_child(0).expect("removed item");
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    assert!(Rc::ptr_eq(&removed, &first));
    assert!(first.visual_parent().is_none());
    assert!(first_content.visual_parent().is_none());
    assert!(second.visual_parent().is_some());
    assert!(second_content.visual_parent().is_some());
}

#[test]
fn custom_grid_splitter_resizes_columns_without_a_callback() {
    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_attached("Grid", "column", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter.clone();
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 2.0, y: 4.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 22.0, y: 4.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );
}

#[test]
fn custom_grid_splitter_resizes_rows_without_a_callback() {
    let grid = Grid::new();
    grid.set_columns(vec![GridLength::Star(1.0)]);
    grid.set_rows(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Rows);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_attached("Grid", "row", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter;
    layout_root(
        &root,
        Size {
            width: 100.0,
            height: 206.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 4.0, y: 2.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 4.0, y: 22.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        grid.rows.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );
}

#[test]
fn custom_grid_splitter_rejects_out_of_range_pair_without_transaction() {
    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![GridLength::Fixed(100.0), GridLength::Fixed(100.0)]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::CurrentAndNext);
    splitter.set_attached("Grid", "column", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter.clone();
    layout_root(
        &root,
        Size {
            width: 200.0,
            height: 100.0,
        },
    );

    let started = Rc::new(RefCell::new(0));
    let delta = Rc::new(RefCell::new(0));
    let completed = Rc::new(RefCell::new(0));
    let started_for_callback = started.clone();
    splitter.set_on_resize_started(Box::new(move |_| {
        *started_for_callback.borrow_mut() += 1;
    }));
    let delta_for_callback = delta.clone();
    splitter.set_on_resize_delta(Box::new(move |_| {
        *delta_for_callback.borrow_mut() += 1;
    }));
    let completed_for_callback = completed.clone();
    splitter.set_on_resize_completed(Box::new(move |_| {
        *completed_for_callback.borrow_mut() += 1;
    }));

    let original = grid.columns.borrow().clone();
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 150.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 170.0, y: 50.0 }, None),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_released",
        &pointer(Point { x: 170.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );

    assert_eq!(*started.borrow(), 0);
    assert_eq!(*delta.borrow(), 0);
    assert_eq!(*completed.borrow(), 0);
    assert_eq!(*grid.columns.borrow(), original);
}

#[test]
fn a_resize_abandoned_while_its_delta_is_notified_does_not_complete() {
    for keyboard in [false, true] {
        let grid = Grid::new();
        let columns = [100.0, 6.0, 100.0].map(GridLength::Fixed);
        grid.set_rows(vec![GridLength::Star(1.0)]);
        grid.set_columns(columns.to_vec());
        let splitter = CustomGridSplitter::new_splitter();
        splitter.set_resize_direction(GridResizeDirection::Columns);
        splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
        splitter.set_attached("Grid", "column", 1i32);
        grid.children().add(splitter.clone());
        let root: Rc<dyn UIElementExt> = grid.clone();
        let target: Rc<dyn UIElementExt> = splitter.clone();
        let size = Size {
            width: 206.0,
            height: 100.0,
        };
        layout_root(&root, size);
        let weak = Rc::downgrade(&splitter);
        splitter.set_on_resize_delta(Box::new(move |_| weak.upgrade().unwrap().abandon_resize()));
        let completed = Rc::new(RefCell::new(0));
        let count = completed.clone();
        splitter.set_on_resize_completed(Box::new(move |_| *count.borrow_mut() += 1));
        if keyboard {
            let key = elwindui_core::input::KeyEventArgs {
                key: elwindui_core::input::Key::Right,
                modifiers: Default::default(),
                is_repeat: false,
            };
            dispatch_routed(&target, "on_key_down", &key, &RoutedEventArgs::default());
        } else {
            for (name, x) in [
                ("on_pointer_pressed", 103.0),
                ("on_pointer_released", 123.0),
            ] {
                let event = pointer(Point { x, y: 50.0 }, Some(MouseButton::Left));
                dispatch_routed(&target, name, &event, &RoutedEventArgs::default());
            }
        }
        assert_eq!(*completed.borrow(), 0, "keyboard {keyboard}");
        assert_eq!(grid.columns.borrow().as_slice(), &columns);
    }
}

#[test]
fn custom_grid_splitter_release_applies_and_notifies_final_delta() {
    #[derive(Debug, PartialEq)]
    enum ResizeObservation {
        Delta {
            delta: f32,
            cumulative_delta: f32,
            columns: Vec<GridLength>,
        },
        Completed {
            cumulative_delta: f32,
            canceled: bool,
            columns: Vec<GridLength>,
        },
    }

    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_attached("Grid", "column", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter.clone();
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );

    let observations = Rc::new(RefCell::new(Vec::<ResizeObservation>::new()));
    let observations_for_delta = observations.clone();
    let grid_for_delta = grid.clone();
    splitter.set_on_resize_delta(Box::new(move |payload| {
        observations_for_delta
            .borrow_mut()
            .push(ResizeObservation::Delta {
                delta: payload.delta,
                cumulative_delta: payload.cumulative_delta,
                columns: grid_for_delta.columns.borrow().clone(),
            });
    }));
    let observations_for_completed = observations.clone();
    let grid_for_completed = grid.clone();
    splitter.set_on_resize_completed(Box::new(move |payload| {
        observations_for_completed
            .borrow_mut()
            .push(ResizeObservation::Completed {
                cumulative_delta: payload.cumulative_delta,
                canceled: payload.canceled,
                columns: grid_for_completed.columns.borrow().clone(),
            });
    }));

    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 111.0, y: 50.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(108.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(92.0),
        ]
    );
    dispatch_routed(
        &target,
        "on_pointer_released",
        &pointer(Point { x: 123.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );

    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );
    assert_eq!(
        &*observations.borrow(),
        &[
            ResizeObservation::Delta {
                delta: 8.0,
                cumulative_delta: 8.0,
                columns: vec![
                    GridLength::Fixed(108.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(92.0),
                ],
            },
            ResizeObservation::Delta {
                delta: 12.0,
                cumulative_delta: 20.0,
                columns: vec![
                    GridLength::Fixed(120.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(80.0),
                ],
            },
            ResizeObservation::Completed {
                cumulative_delta: 20.0,
                canceled: false,
                columns: vec![
                    GridLength::Fixed(120.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(80.0),
                ],
            },
        ]
    );

    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 123.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 131.0, y: 50.0 }, None),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_released",
        &pointer(Point { x: 131.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        &*observations.borrow(),
        &[
            ResizeObservation::Delta {
                delta: 8.0,
                cumulative_delta: 8.0,
                columns: vec![
                    GridLength::Fixed(108.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(92.0),
                ],
            },
            ResizeObservation::Delta {
                delta: 12.0,
                cumulative_delta: 20.0,
                columns: vec![
                    GridLength::Fixed(120.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(80.0),
                ],
            },
            ResizeObservation::Completed {
                cumulative_delta: 20.0,
                canceled: false,
                columns: vec![
                    GridLength::Fixed(120.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(80.0),
                ],
            },
            ResizeObservation::Delta {
                delta: 8.0,
                cumulative_delta: 8.0,
                columns: vec![
                    GridLength::Fixed(128.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(72.0),
                ],
            },
            ResizeObservation::Completed {
                cumulative_delta: 8.0,
                canceled: false,
                columns: vec![
                    GridLength::Fixed(128.0),
                    GridLength::Fixed(6.0),
                    GridLength::Fixed(72.0),
                ],
            },
        ]
    );
}

#[test]
fn custom_grid_splitter_auto_direction_uses_arranged_aspect_ratio() {
    let columns_grid = Grid::new();
    columns_grid.set_rows(vec![GridLength::Star(1.0)]);
    columns_grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let columns_splitter = CustomGridSplitter::new_splitter();
    columns_splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    columns_splitter.set_attached("Grid", "column", 1i32);
    columns_grid.children().add(columns_splitter.clone());
    let columns_root: Rc<dyn UIElementExt> = columns_grid.clone();
    let columns_target: Rc<dyn UIElementExt> = columns_splitter.clone();
    layout_root(
        &columns_root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    dispatch_routed(
        &columns_target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &columns_target,
        "on_pointer_moved",
        &pointer(Point { x: 123.0, y: 50.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        columns_grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );

    let rows_grid = Grid::new();
    rows_grid.set_columns(vec![GridLength::Star(1.0)]);
    rows_grid.set_rows(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let rows_splitter = CustomGridSplitter::new_splitter();
    rows_splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    rows_splitter.set_attached("Grid", "row", 1i32);
    rows_grid.children().add(rows_splitter.clone());
    let rows_root: Rc<dyn UIElementExt> = rows_grid.clone();
    let rows_target: Rc<dyn UIElementExt> = rows_splitter.clone();
    layout_root(
        &rows_root,
        Size {
            width: 100.0,
            height: 206.0,
        },
    );
    dispatch_routed(
        &rows_target,
        "on_pointer_pressed",
        &pointer(Point { x: 50.0, y: 103.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &rows_target,
        "on_pointer_moved",
        &pointer(Point { x: 50.0, y: 123.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        rows_grid.rows.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );
}

#[test]
fn custom_grid_splitter_auto_direction_prioritizes_alignment() {
    let grid = Grid::new();
    grid.set_rows(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_horizontal_alignment(HorizontalAlignment::Left);
    splitter.set_vertical_alignment(VerticalAlignment::Top);
    splitter.set_attached("Grid", "column", 1i32);
    splitter.set_attached("Grid", "row", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter;
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 206.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 103.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 123.0, y: 123.0 }, None),
        &RoutedEventArgs::default(),
    );

    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );
    assert_eq!(
        grid.rows.borrow().as_slice(),
        &[
            GridLength::Fixed(100.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(100.0),
        ]
    );
}

#[test]
fn custom_grid_splitter_invalid_pair_is_a_noop() {
    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![GridLength::Fixed(100.0), GridLength::Fixed(6.0)]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndCurrent);
    splitter.set_attached("Grid", "column", 0i32);
    grid.children().add(splitter.clone());
    let started = Rc::new(RefCell::new(0));
    let started_for_callback = started.clone();
    splitter.set_on_resize_started(Box::new(move |_| {
        *started_for_callback.borrow_mut() += 1;
    }));
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter;
    layout_root(
        &root,
        Size {
            width: 106.0,
            height: 100.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 4.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 123.0, y: 4.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(*started.borrow(), 0);
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[GridLength::Fixed(100.0), GridLength::Fixed(6.0)]
    );
}

#[test]
fn custom_grid_splitter_freezes_properties_until_the_next_pointer_transaction() {
    let grid = Grid::new();
    grid.set_rows(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_attached("Grid", "column", 1i32);
    splitter.set_attached("Grid", "row", 1i32);
    grid.children().add(splitter.clone());
    let starts = Rc::new(RefCell::new(0));
    let starts_for_callback = starts.clone();
    splitter.set_on_resize_started(Box::new(move |_| {
        *starts_for_callback.borrow_mut() += 1;
    }));
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter.clone();
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 206.0,
        },
    );

    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 103.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 103.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    splitter.set_resize_direction(GridResizeDirection::Rows);
    splitter.set_resize_behavior(GridResizeBehavior::CurrentAndNext);
    splitter.set_drag_increment(16.0);
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 123.0, y: 123.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(*starts.borrow(), 1);
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );
    assert_eq!(
        grid.rows.borrow().as_slice(),
        &[
            GridLength::Fixed(100.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(100.0),
        ]
    );
    dispatch_routed(
        &target,
        "on_pointer_canceled",
        &PointerEventArgs {
            position: Point { x: 123.0, y: 123.0 },
            screen_position: None,
            button: None,
            modifiers: KeyModifiers::default(),
        },
        &RoutedEventArgs::default(),
    );
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 206.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 103.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 103.0, y: 123.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(*starts.borrow(), 2);
    assert_eq!(
        grid.rows.borrow().as_slice(),
        &[
            GridLength::Fixed(100.0),
            GridLength::Fixed(22.0),
            GridLength::Fixed(84.0),
        ]
    );
}

#[test]
fn custom_grid_splitter_parent_level_reads_placement_from_the_ancestor_control() {
    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let wrapper = Control::new();
    wrapper.set_attached("Grid", "column", 1i32);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_parent_level(1);
    wrapper
        .as_ui_element()
        .visual_collection
        .add(splitter.clone());
    grid.children().add(wrapper);
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter.clone();
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 50.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 123.0, y: 50.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(120.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(80.0),
        ]
    );
}

#[test]
fn custom_grid_splitter_uses_grid_constraints_without_cumulative_drift() {
    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    grid.set_column_constraints(vec![
        GridTrackConstraint {
            min: Some(100.0),
            max: Some(115.0),
        },
        GridTrackConstraint::default(),
        GridTrackConstraint {
            min: Some(90.0),
            max: Some(100.0),
        },
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_attached("Grid", "column", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    let target: Rc<dyn UIElementExt> = splitter;
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 4.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 153.0, y: 4.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(110.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(90.0),
        ]
    );
    dispatch_routed(
        &target,
        "on_pointer_moved",
        &pointer(Point { x: 105.0, y: 4.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(102.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(98.0),
        ]
    );
}

#[test]
fn source_selection_is_not_echoed_and_invalid_selection_has_no_content() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let first_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let second_content = elwindui_custom_controls::core::ui::TextBlock::new();
    first.set_content(first_content.clone());
    second.set_content(second_content.clone());
    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone(), second.clone()]);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let changes_for_callback = changes.clone();
    view.set_on_selected_index_change(Box::new(move |index| {
        changes_for_callback.borrow_mut().push(index);
    }));

    view.set_selected_index(99);
    assert_eq!(view.selected_index(), 99);
    assert!(changes.borrow().is_empty());
    let size = Size {
        width: 240.0,
        height: 120.0,
    };
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(&root, size);
    assert!(!page_shown(
        &(first_content.clone() as Rc<dyn UIElementExt>)
    ));
    assert!(!page_shown(
        &(second_content.clone() as Rc<dyn UIElementExt>)
    ));

    assert!(view.select_index(1));
    assert_eq!(&*changes.borrow(), &[1]);
    layout_root(&root, size);
    assert!(!page_shown(
        &(first_content.clone() as Rc<dyn UIElementExt>)
    ));
    assert_eq!(second_content.arranged_width(), Some(240.0));
}

#[test]
fn selected_content_is_arranged_below_top_strip_and_unselected_is_collapsed() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    first.set_content(elwindui_custom_controls::core::ui::TextBlock::new());
    second.set_content(elwindui_custom_controls::core::ui::TextBlock::new());
    let view = CustomTabView::new_view();
    view.set_children(vec![first.clone(), second.clone()]);
    let size = Size {
        width: 240.0,
        height: 120.0,
    };
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(&root, size);

    let first_content = first.content();
    let second_content = second.content();
    let content_presenter = first_content
        .visual_parent()
        .expect("selected content presenter");
    // The presenter sits below the strip in the content area (an empty header slot above it).
    assert_eq!(
        absolute_offset(&content_presenter),
        Point { x: 0.0, y: 40.0 }
    );
    assert_eq!(
        first_content.arranged_offset(),
        Some(Point { x: 0.0, y: 0.0 })
    );
    assert_eq!(first_content.arranged_width(), Some(240.0));
    assert_eq!(first_content.arranged_height(), Some(80.0));
    assert!(!page_shown(&second_content));
    assert!(page_shown(&first_content));
    assert!(second_content.clip_to_bounds());

    view.set_tab_strip_position(TabStripPosition::Bottom);
    layout_root(&root, size);
    assert_eq!(
        absolute_offset(&content_presenter),
        Point { x: 0.0, y: 0.0 }
    );
    assert_eq!(first_content.arranged_height(), Some(80.0));
}

#[test]
fn repeated_selection_retains_page_owners_and_only_switches_active_rectangles() {
    let first = CustomTabViewItem::new_item();
    let second = CustomTabViewItem::new_item();
    let third = CustomTabViewItem::new_item();
    let first_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let second_content = elwindui_custom_controls::core::ui::TextBlock::new();
    let third_content = elwindui_custom_controls::core::ui::TextBlock::new();
    first.set_content(first_content.clone());
    second.set_content(second_content.clone());
    third.set_content(third_content.clone());
    let view = CustomTabView::new_view();
    view.set_children(vec![first, second, third]);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 320.0,
        height: 160.0,
    };
    layout_root(&root, size);
    let first_parent = first_content.visual_parent().expect("first content parent");
    let second_parent = second_content
        .visual_parent()
        .expect("second content parent");
    let third_parent = third_content.visual_parent().expect("third content parent");

    assert!(view.select_index(1));
    layout_root(&root, size);
    assert!(!page_shown(
        &(first_content.clone() as Rc<dyn UIElementExt>)
    ));
    assert_eq!(second_content.arranged_width(), Some(320.0));
    assert!(!page_shown(
        &(third_content.clone() as Rc<dyn UIElementExt>)
    ));
    assert!(
        first_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &first_parent))
    );
    assert!(
        second_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &second_parent))
    );
    assert!(
        third_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &third_parent))
    );

    assert!(view.select_index(2));
    layout_root(&root, size);
    assert!(!page_shown(
        &(second_content.clone() as Rc<dyn UIElementExt>)
    ));
    assert_eq!(third_content.arranged_width(), Some(320.0));
    assert!(
        first_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &first_parent))
    );
    assert!(
        second_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &second_parent))
    );
    assert!(
        third_content
            .visual_parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &third_parent))
    );
}

#[test]
fn close_affordance_is_composed_and_respects_presentation() {
    let item = CustomTabViewItem::new_item();
    item.set_header("document".to_string());
    let view = CustomTabView::new_view();
    view.set_children(vec![item.clone()]);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    assert!(close_icon_is_vector(&item));

    view.set_close_button_presentation(CloseButtonPresentation::Never);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let _never = RenderTree::new::<()>(&root);
    assert!(!close_icon_is_vector(&item));

    view.set_close_button_presentation(CloseButtonPresentation::OnPointerOver);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let target: Rc<dyn UIElementExt> = item.clone();
    dispatch_routed(
        &target,
        "on_pointer_entered",
        &pointer(Point { x: 1.0, y: 1.0 }, None),
        &RoutedEventArgs::default(),
    );
    assert!(close_icon_is_vector(&item));
}

#[test]
fn custom_grid_splitter_default_template_is_six_by_six() {
    let splitter = CustomGridSplitter::new_splitter();
    let root: Rc<dyn UIElementExt> = splitter.clone();
    let available = Size {
        width: 240.0,
        height: 120.0,
    };

    layout_root(&root, available);
    assert_eq!(
        splitter.measured_size(),
        Some(Size {
            width: 6.0,
            height: 6.0
        })
    );
}

#[test]
fn custom_grid_splitter_visual_follows_explicit_axis() {
    let splitter = CustomGridSplitter::new_splitter();
    let root: Rc<dyn UIElementExt> = splitter.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );

    let template_root = splitter.__template_root().expect("splitter template root");
    let parts = template_root.visual_children();
    let background = parts[0]
        .as_any()
        .downcast_ref::<Rectangle>()
        .expect("splitter state background");
    // The pointer-over/pressed state background fills the whole hit target.
    assert_eq!(background.arranged_width(), splitter.arranged_width());
    assert_eq!(background.arranged_height(), splitter.arranged_height());
    let rectangle = parts[1]
        .as_any()
        .downcast_ref::<Rectangle>()
        .expect("splitter grip rectangle");
    assert_eq!(rectangle.width(), Some(6.0));
    assert_eq!(rectangle.height(), Some(6.0));
    assert_eq!(
        rectangle.horizontal_alignment(),
        HorizontalAlignment::Center
    );
    assert_eq!(rectangle.vertical_alignment(), VerticalAlignment::Center);

    splitter.set_resize_direction(GridResizeDirection::Columns);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(rectangle.width(), Some(4.0));
    assert_eq!(rectangle.height(), Some(24.0));
    assert_eq!(rectangle.min_height(), None);
    assert_eq!(
        rectangle.horizontal_alignment(),
        HorizontalAlignment::Center
    );
    assert_eq!(rectangle.vertical_alignment(), VerticalAlignment::Center);
    assert_eq!(rectangle.arranged_width(), Some(4.0));
    assert_eq!(rectangle.arranged_height(), Some(24.0));

    splitter.set_resize_direction(GridResizeDirection::Rows);
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(rectangle.width(), Some(24.0));
    assert_eq!(rectangle.height(), Some(4.0));
    assert_eq!(rectangle.min_width(), None);
    assert_eq!(
        rectangle.horizontal_alignment(),
        HorizontalAlignment::Center
    );
    assert_eq!(rectangle.vertical_alignment(), VerticalAlignment::Center);
    assert_eq!(rectangle.arranged_width(), Some(24.0));
    assert_eq!(rectangle.arranged_height(), Some(4.0));
}

#[test]
fn pointer_dispatcher_implicit_capture_completes_tab_outside_and_cancels() {
    let item = CustomTabViewItem::new_item();
    let view = CustomTabView::new_view();
    view.set_children(vec![item]);
    let completed = Rc::new(RefCell::new(Vec::<TabDragCompleted>::new()));
    let completed_for_callback = completed.clone();
    view.set_on_tab_drag_completed(Box::new(move |payload| {
        completed_for_callback.borrow_mut().push(payload);
    }));
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 240.0,
            height: 120.0,
        },
    );
    let dispatcher = elwindui_custom_controls::core::input::PointerDispatcher::new();
    let focus = elwindui_custom_controls::core::focus::FocusTracker::new();
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Pressed(MouseButton::Left),
            Point { x: 8.0, y: 16.0 },
            0.0,
        ),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(RawPointerEventKind::Moved, Point { x: 13.0, y: 16.0 }, 1.0),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Moved,
            Point { x: 500.0, y: 500.0 },
            2.0,
        ),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Released(MouseButton::Left),
            Point { x: 500.0, y: 500.0 },
            3.0,
        ),
    );
    assert_eq!(completed.borrow().len(), 1);
    assert!(!completed.borrow()[0].canceled);

    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Pressed(MouseButton::Left),
            Point { x: 8.0, y: 16.0 },
            4.0,
        ),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(RawPointerEventKind::Moved, Point { x: 13.0, y: 16.0 }, 5.0),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Canceled,
            Point { x: 500.0, y: 500.0 },
            6.0,
        ),
    );
    assert_eq!(completed.borrow().len(), 2);
    assert!(completed.borrow()[1].canceled);
}

#[test]
fn pointer_dispatcher_cancellation_restores_grid_before_notification() {
    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_attached("Grid", "column", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    let original = grid.columns.borrow().clone();
    let completed = Rc::new(RefCell::new(
        Vec::<GridSplitterResizeCompletedEventArgs>::new(),
    ));
    let completed_for_callback = completed.clone();
    let observed = Rc::new(RefCell::new(Vec::<Vec<GridLength>>::new()));
    let observed_for_callback = observed.clone();
    let grid_for_callback = grid.clone();
    let delta_observed = Rc::new(RefCell::new(Vec::<Vec<GridLength>>::new()));
    let delta_observed_for_callback = delta_observed.clone();
    let grid_for_delta = grid.clone();
    splitter.set_on_resize_delta(Box::new(move |_| {
        delta_observed_for_callback
            .borrow_mut()
            .push(grid_for_delta.columns.borrow().clone());
    }));
    splitter.set_on_resize_completed(Box::new(move |payload| {
        completed_for_callback.borrow_mut().push(payload);
        observed_for_callback
            .borrow_mut()
            .push(grid_for_callback.columns.borrow().clone());
    }));
    let dispatcher = elwindui_custom_controls::core::input::PointerDispatcher::new();
    let focus = elwindui_custom_controls::core::focus::FocusTracker::new();
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Pressed(MouseButton::Left),
            Point { x: 103.0, y: 3.0 },
            0.0,
        ),
    );
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(RawPointerEventKind::Moved, Point { x: 123.0, y: 3.0 }, 1.0),
    );
    assert_ne!(grid.columns.borrow().as_slice(), original.as_slice());
    assert_eq!(delta_observed.borrow().len(), 1);
    assert_ne!(delta_observed.borrow()[0], original);
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Canceled,
            Point { x: 500.0, y: 3.0 },
            2.0,
        ),
    );
    assert_eq!(completed.borrow().len(), 1);
    assert!(completed.borrow()[0].canceled);
    assert_eq!(grid.columns.borrow().as_slice(), original.as_slice());
    assert_eq!(observed.borrow().as_slice(), &[original]);
    dispatcher.handle(
        &root,
        &focus,
        raw_pointer(
            RawPointerEventKind::Released(MouseButton::Left),
            Point { x: 500.0, y: 3.0 },
            3.0,
        ),
    );
    assert_eq!(completed.borrow().len(), 1);
}

#[test]
fn keyboard_resize_uses_the_same_grid_engine_and_reports_input_kind() {
    let grid = Grid::new();
    grid.set_rows(vec![GridLength::Star(1.0)]);
    grid.set_columns(vec![
        GridLength::Fixed(100.0),
        GridLength::Fixed(6.0),
        GridLength::Fixed(100.0),
    ]);
    let splitter = CustomGridSplitter::new_splitter();
    splitter.set_resize_direction(GridResizeDirection::Columns);
    splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
    splitter.set_keyboard_increment(10.0);
    splitter.set_attached("Grid", "column", 1i32);
    grid.children().add(splitter.clone());
    let root: Rc<dyn UIElementExt> = grid.clone();
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    assert!(splitter.is_tab_stop());

    let completed = Rc::new(RefCell::new(
        Vec::<GridSplitterResizeCompletedEventArgs>::new(),
    ));
    let deltas = Rc::new(RefCell::new(Vec::new()));
    let started = Rc::new(RefCell::new(Vec::new()));
    let completed_for_callback = completed.clone();
    let deltas_for_callback = deltas.clone();
    let started_for_callback = started.clone();
    splitter.set_on_resize_started(Box::new(move |payload| {
        started_for_callback.borrow_mut().push(payload);
    }));
    splitter.set_on_resize_delta(Box::new(move |payload| {
        deltas_for_callback.borrow_mut().push(payload);
    }));
    splitter.set_on_resize_completed(Box::new(move |payload| {
        completed_for_callback.borrow_mut().push(payload);
    }));
    let key = KeyEventArgs {
        key: Key::Right,
        modifiers: KeyModifiers::default(),
        is_repeat: false,
    };
    let target: Rc<dyn UIElementExt> = splitter;
    let wrong_axis_key = KeyEventArgs {
        key: Key::Up,
        modifiers: KeyModifiers::default(),
        is_repeat: false,
    };
    dispatch_routed(
        &target,
        "on_key_down",
        &wrong_axis_key,
        &RoutedEventArgs::default(),
    );
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(100.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(100.0),
        ]
    );
    assert!(started.borrow().is_empty());
    assert!(deltas.borrow().is_empty());
    assert!(completed.borrow().is_empty());

    dispatch_routed(
        &target,
        "on_pointer_pressed",
        &pointer(Point { x: 103.0, y: 4.0 }, Some(MouseButton::Left)),
        &RoutedEventArgs::default(),
    );
    assert_eq!(started.borrow().len(), 1);
    dispatch_routed(&target, "on_key_down", &key, &RoutedEventArgs::default());
    assert!(deltas.borrow().is_empty());
    assert!(completed.borrow().is_empty());
    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(100.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(100.0),
        ]
    );
    dispatch_routed(
        &target,
        "on_pointer_canceled",
        &PointerEventArgs {
            position: Point { x: 103.0, y: 4.0 },
            screen_position: None,
            button: None,
            modifiers: KeyModifiers::default(),
        },
        &RoutedEventArgs::default(),
    );
    assert_eq!(completed.borrow().len(), 1);
    assert!(completed.borrow()[0].canceled);
    layout_root(
        &root,
        Size {
            width: 206.0,
            height: 100.0,
        },
    );
    dispatch_routed(&target, "on_key_down", &key, &RoutedEventArgs::default());

    assert_eq!(
        grid.columns.borrow().as_slice(),
        &[
            GridLength::Fixed(110.0),
            GridLength::Fixed(6.0),
            GridLength::Fixed(90.0),
        ]
    );
    assert_eq!(started.borrow().len(), 2);
    assert_eq!(deltas.borrow().len(), 1);
    assert_eq!(deltas.borrow()[0].delta, 10.0);
    assert_eq!(deltas.borrow()[0].cumulative_delta, 10.0);
    assert_eq!(
        deltas.borrow()[0].input_kind,
        GridSplitterInputKind::Keyboard
    );
    assert!(deltas.borrow()[0].position.is_none());
    assert_eq!(completed.borrow().len(), 2);
    assert!(!completed.borrow()[1].canceled);
    assert_eq!(
        completed.borrow()[1].input_kind,
        GridSplitterInputKind::Keyboard
    );
    assert!(completed.borrow()[1].position.is_none());
}

/// Issue #334: presses the add button (center) through real pointer dispatch.
fn click_center(root: &Rc<dyn UIElementExt>, target: &Rc<dyn UIElementExt>) {
    let origin = absolute_offset(target);
    let point = Point {
        x: origin.x + target.arranged_width().unwrap_or(0.0) / 2.0,
        y: origin.y + target.arranged_height().unwrap_or(0.0) / 2.0,
    };
    let dispatcher = elwindui_custom_controls::core::input::PointerDispatcher::new();
    let focus = elwindui_custom_controls::core::focus::FocusTracker::new();
    for (kind, timestamp) in [
        (RawPointerEventKind::Pressed(MouseButton::Left), 0.0),
        (RawPointerEventKind::Released(MouseButton::Left), 1.0),
    ] {
        dispatcher.handle(root, &focus, raw_pointer(kind, point, timestamp));
    }
}

fn add_view(
    count: usize,
) -> (
    Rc<CustomTabView>,
    Rc<RefCell<usize>>,
    Rc<RefCell<Vec<usize>>>,
) {
    let view = CustomTabView::new_view();
    view.set_children((0..count).map(|_| CustomTabViewItem::new_item()).collect());
    let adds = Rc::new(RefCell::new(0));
    let sink = adds.clone();
    view.set_on_add_request(Box::new(move || *sink.borrow_mut() += 1));
    let selections = Rc::new(RefCell::new(Vec::new()));
    let sink = selections.clone();
    view.set_on_selected_index_change(Box::new(move |index| sink.borrow_mut().push(index)));
    (view, adds, selections)
}

#[test]
fn add_button_is_hidden_by_default_and_reserves_no_strip_width() {
    let (view, _, _) = add_view(2);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 600.0,
        height: 120.0,
    };
    layout_root(&root, size);
    assert!(!view.show_add_button());
    assert!(view.add_button().is_none());
    let hidden_widths: Vec<f32> = <CustomTabView as CustomTabViewExt>::children(&*view)
        .iter()
        .map(|item| item.arranged_width().unwrap_or(0.0))
        .collect();

    view.set_show_add_button(true);
    layout_root(&root, size);
    let button = view.add_button().expect("shown add button");
    let last: Rc<dyn UIElementExt> =
        <CustomTabView as CustomTabViewExt>::children(&*view)[1].clone();
    // A generic header's arranged rect extends its 4 px outline feet past the logical edge, so
    // the 4 px gap puts the button exactly at the last arranged header's end.
    let last_end = absolute_offset(&last).x + last.arranged_width().unwrap() - 4.0;
    let button_x = absolute_offset(&button).x;
    assert_eq!(button.arranged_width(), Some(32.0));
    assert!(
        (button_x - (last_end + 4.0)).abs() < 0.5,
        "the add button follows the last header: button {button_x} last end {last_end}"
    );

    view.set_show_add_button(false);
    layout_root(&root, size);
    assert!(view.add_button().is_none());
    let widths: Vec<f32> = <CustomTabView as CustomTabViewExt>::children(&*view)
        .iter()
        .map(|item| item.arranged_width().unwrap_or(0.0))
        .collect();
    assert_eq!(
        widths, hidden_widths,
        "hiding the button gives its width back"
    );
}

#[test]
fn add_button_click_requests_once_without_changing_tabs_or_selection() {
    for position in [TabStripPosition::Top, TabStripPosition::Bottom] {
        let (view, adds, selections) = add_view(2);
        view.set_tab_strip_position(position);
        view.set_selected_index(1);
        view.set_show_add_button(true);
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(
            &root,
            Size {
                width: 600.0,
                height: 120.0,
            },
        );
        let button = view.add_button().expect("shown add button");
        click_center(&root, &button);
        assert_eq!(*adds.borrow(), 1, "{position:?}: one request per click");
        assert_eq!(
            view.children().len(),
            2,
            "{position:?}: the list is unchanged"
        );
        assert_eq!(
            view.selected_index(),
            1,
            "{position:?}: the selection is unchanged"
        );
        assert!(selections.borrow().is_empty());
    }
}

#[test]
fn add_button_shows_with_no_tabs_and_in_a_narrow_strip() {
    let (view, adds, _) = add_view(0);
    view.set_show_add_button(true);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 300.0,
            height: 120.0,
        },
    );
    let button = view.add_button().expect("shown with no tabs");
    click_center(&root, &button);
    assert_eq!(*adds.borrow(), 1);
    assert!(view.children().is_empty());

    // Narrow: the button keeps its slot inside the strip and the tabs share the rest.
    let (view, _, _) = add_view(6);
    view.set_show_add_button(true);
    let root: Rc<dyn UIElementExt> = view.clone();
    let width = 240.0;
    layout_root(
        &root,
        Size {
            width,
            height: 120.0,
        },
    );
    let button = view.add_button().expect("shown");
    let end = absolute_offset(&button).x + button.arranged_width().unwrap();
    assert!(
        end <= width + 0.5,
        "the add button stays inside the strip: {end}"
    );
}

#[test]
fn add_button_keeps_a_lone_bottom_tab_strip_visible() {
    let (view, _, _) = add_view(1);
    view.set_tab_strip_position(TabStripPosition::Bottom);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 400.0,
        height: 120.0,
    };
    layout_root(&root, size);
    assert!(view.add_button().is_none());
    let item: Rc<dyn UIElementExt> =
        <CustomTabView as CustomTabViewExt>::children(&*view)[0].clone();
    assert_eq!(
        item.arranged_height().unwrap_or(0.0),
        0.0,
        "a lone bottom tab hides its strip"
    );

    view.set_show_add_button(true);
    layout_root(&root, size);
    let button = view.add_button().expect("shown");
    assert!(button.arranged_height().unwrap_or(0.0) > 0.0);
    assert!(
        item.arranged_height().unwrap_or(0.0) > 0.0,
        "the strip is shown"
    );
}

#[test]
fn rejected_close_request_keeps_the_item() {
    let (view, _, _) = add_view(2);
    let requests = Rc::new(RefCell::new(Vec::new()));
    let sink = requests.clone();
    // The application declines every request: it records it and changes nothing.
    view.set_on_close_request(Box::new(move |index| sink.borrow_mut().push(index)));
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 600.0,
            height: 120.0,
        },
    );
    let second = <CustomTabView as CustomTabViewExt>::children(&*view)[1].clone();
    let close = second.close_button();
    click_center(&root, &close);
    assert_eq!(*requests.borrow(), [1]);
    assert_eq!(view.children().len(), 2);
}

fn find_button(
    nodes: &[elwindui_custom_controls::core::accessibility::AccessibilitySnapshotNode],
    label: &str,
) -> Option<elwindui_custom_controls::core::accessibility::AccessibilityId> {
    use elwindui_custom_controls::core::accessibility::AccessibilityRole;
    nodes.iter().find_map(|node| {
        (node.semantics.role == AccessibilityRole::Button
            && node.semantics.label.as_deref() == Some(label))
        .then_some(node.id)
        .or_else(|| find_button(&node.children, label))
    })
}

/// Issue #334 review: the shown add button is an accessible Button named by `add_button_label`
/// that advertises Activate; one Activate requests one add without touching tabs or selection,
/// and the hidden button is not exposed.
#[test]
fn add_button_is_an_accessible_button_only_while_shown() {
    use elwindui_custom_controls::core::accessibility::{
        AccessibilityAction, AccessibilityActionKind, AccessibilityRuntime,
    };
    let (view, adds, selections) = add_view(2);
    view.set_add_button_label("タブを追加".to_string());
    view.set_show_add_button(true);
    view.set_selected_index(1);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 600.0,
        height: 120.0,
    };
    layout_root(&root, size);
    let runtime = AccessibilityRuntime::new();
    let snapshot = runtime.rebuild(&root);
    let id = find_button(&snapshot.roots, "タブを追加").expect("the add button is exposed");
    let button = view.add_button().expect("shown");
    let semantics = button.accessibility_semantics().expect("semantics");
    assert_eq!(semantics.actions, [AccessibilityActionKind::Activate]);

    assert!(runtime.dispatch_action(id, AccessibilityAction::Activate));
    assert_eq!(*adds.borrow(), 1, "one Activate requests one add");
    assert_eq!(view.children().len(), 2);
    assert_eq!(view.selected_index(), 1);
    assert!(selections.borrow().is_empty());

    view.set_show_add_button(false);
    layout_root(&root, size);
    let snapshot = runtime.rebuild(&root);
    assert!(
        find_button(&snapshot.roots, "タブを追加").is_none(),
        "the hidden add button is not exposed"
    );
}

/// Issue #359: a CustomTabView with `count` items, each page a TextBlock labelled `page-<i>`.
fn accessible_tab_view(
    count: usize,
) -> (
    Rc<CustomTabView>,
    Rc<RefCell<Vec<usize>>>,
    Rc<RefCell<Vec<usize>>>,
) {
    let (view, _, selections, closes) = accessible_tab_view_with_items(count);
    (view, selections, closes)
}

fn accessible_tab_view_with_items(
    count: usize,
) -> (
    Rc<CustomTabView>,
    Vec<Rc<CustomTabViewItem>>,
    Rc<RefCell<Vec<usize>>>,
    Rc<RefCell<Vec<usize>>>,
) {
    use elwindui_custom_controls::core::ui::{TextBlock, TextBlockExt};
    let view = CustomTabView::new_view();
    let items: Vec<Rc<CustomTabViewItem>> = (0..count)
        .map(|index| {
            let item = CustomTabViewItem::new_item();
            item.set_header(format!("Doc {index}"));
            let page = TextBlock::new();
            page.set_text(&format!("page-{index}"));
            item.set_content(page as Rc<dyn UIElementExt>);
            item
        })
        .collect();
    view.set_children(items.clone());
    let selections = Rc::new(RefCell::new(Vec::new()));
    let sink = selections.clone();
    view.set_on_selected_index_change(Box::new(move |index| sink.borrow_mut().push(index)));
    let closes = Rc::new(RefCell::new(Vec::new()));
    let sink = closes.clone();
    view.set_on_close_request(Box::new(move |index| sink.borrow_mut().push(index)));
    (view, items, selections, closes)
}

/// Flattened `(role, label, selected, depth)` of a snapshot, in traversal order.
fn semantic_outline(
    nodes: &[elwindui_custom_controls::core::accessibility::AccessibilitySnapshotNode],
    depth: usize,
    out: &mut Vec<(
        elwindui_custom_controls::core::accessibility::AccessibilityRole,
        String,
        Option<bool>,
        usize,
    )>,
) {
    for node in nodes {
        out.push((
            node.semantics.role,
            node.semantics.label.clone().unwrap_or_default(),
            node.semantics.state.selected,
            depth,
        ));
        semantic_outline(&node.children, depth + 1, out);
    }
}

fn find_node_id(
    nodes: &[elwindui_custom_controls::core::accessibility::AccessibilitySnapshotNode],
    role: elwindui_custom_controls::core::accessibility::AccessibilityRole,
    label: &str,
) -> Option<elwindui_custom_controls::core::accessibility::AccessibilityId> {
    nodes.iter().find_map(|node| {
        (node.semantics.role == role && node.semantics.label.as_deref() == Some(label))
            .then_some(node.id)
            .or_else(|| find_node_id(&node.children, role, label))
    })
}

/// Issue #359: every item is a Tab named by its header with its selected state, its close
/// button is a Button child of that Tab, and only the selected page's content is exposed.
#[test]
fn tabs_close_buttons_and_only_the_selected_page_are_exposed() {
    use elwindui_custom_controls::core::accessibility::{
        AccessibilityActionKind, AccessibilityRole, AccessibilityRuntime,
    };
    let (view, _, _) = accessible_tab_view(2);
    view.set_selected_index(0);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 600.0,
        height: 300.0,
    };
    layout_root(&root, size);
    let runtime = AccessibilityRuntime::new();
    let snapshot = runtime.rebuild(&root);
    let mut outline = Vec::new();
    semantic_outline(&snapshot.roots, 0, &mut outline);
    assert_eq!(
        outline,
        vec![
            (AccessibilityRole::TabList, String::new(), None, 0),
            (AccessibilityRole::Tab, "Doc 0".to_string(), Some(true), 1),
            (
                AccessibilityRole::Button,
                "Close Doc 0".to_string(),
                None,
                2
            ),
            (AccessibilityRole::Tab, "Doc 1".to_string(), Some(false), 1),
            (
                AccessibilityRole::Button,
                "Close Doc 1".to_string(),
                None,
                2
            ),
            (AccessibilityRole::StaticText, "page-0".to_string(), None, 1),
        ],
        "tabs in order with their close buttons, then only the selected page"
    );
    let tab = snapshot.roots[0].children[0].semantics.clone();
    assert_eq!(
        tab.actions,
        [
            AccessibilityActionKind::Activate,
            AccessibilityActionKind::Select
        ]
    );

    view.set_selected_index(1);
    layout_root(&root, size);
    let snapshot = runtime.rebuild(&root);
    let mut outline = Vec::new();
    semantic_outline(&snapshot.roots, 0, &mut outline);
    assert_eq!(outline[1].2, Some(false));
    assert_eq!(outline[3].2, Some(true));
    assert_eq!(
        outline.last().map(|entry| entry.1.as_str()),
        Some("page-1"),
        "the shown page swaps with the selection"
    );
    assert!(
        find_node_id(&snapshot.roots, AccessibilityRole::StaticText, "page-0").is_none(),
        "the unselected page is not exposed"
    );
}

/// Issue #359: Activate on a tab selects it through the user path (one notification); Activate
/// on a close button requests that close once and leaves the list as it is.
#[test]
fn tab_and_close_button_activate_use_the_input_paths() {
    use elwindui_custom_controls::core::accessibility::{
        AccessibilityAction, AccessibilityRole, AccessibilityRuntime,
    };
    let (view, selections, closes) = accessible_tab_view(3);
    view.set_selected_index(0);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 600.0,
        height: 300.0,
    };
    layout_root(&root, size);
    let runtime = AccessibilityRuntime::new();
    let snapshot = runtime.rebuild(&root);
    let tab = find_node_id(&snapshot.roots, AccessibilityRole::Tab, "Doc 2").expect("tab");
    assert!(runtime.dispatch_action(tab, AccessibilityAction::Activate));
    assert_eq!(view.selected_index(), 2);
    assert_eq!(*selections.borrow(), [2], "one user selection notification");
    assert!(
        runtime.dispatch_action(tab, AccessibilityAction::Activate),
        "activating the selected tab is still handled"
    );
    assert_eq!(
        *selections.borrow(),
        [2],
        "no notification without a change"
    );

    layout_root(&root, size);
    let snapshot = runtime.rebuild(&root);
    let second = snapshot.roots[0]
        .children
        .iter()
        .find(|node| node.semantics.label.as_deref() == Some("Doc 1"))
        .expect("Doc 1 tab");
    let close = second.children[0].id;
    assert!(runtime.dispatch_action(close, AccessibilityAction::Activate));
    assert_eq!(*closes.borrow(), [1], "one close request for that tab");
    assert_eq!(
        view.children().len(),
        3,
        "the close request never edits the list"
    );
    assert_eq!(view.selected_index(), 2);
}

/// Issue #359 (review P2-1/P2-2): after the first rebuild, a header edit renames the tab and its
/// "Close <header>" button in place (same IDs and order), a non-closable item drops its button,
/// and reordering the list reorders the tabs.
#[test]
fn tab_semantics_follow_header_edits_closability_and_order_after_mount() {
    use elwindui_custom_controls::core::accessibility::{AccessibilityRole, AccessibilityRuntime};
    let (view, items, _, _) = accessible_tab_view_with_items(2);
    view.set_selected_index(0);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 600.0,
        height: 300.0,
    };
    let runtime = AccessibilityRuntime::new();
    let rebuild = |runtime: &AccessibilityRuntime| {
        layout_root(&root, size);
        let snapshot = runtime.rebuild(&root);
        let mut outline = Vec::new();
        semantic_outline(&snapshot.roots, 0, &mut outline);
        (snapshot, outline)
    };
    let (before, _) = rebuild(&runtime);
    let tab_id = before.roots[0].children[0].id;
    let close_id = before.roots[0].children[0].children[0].id;

    items[0].set_header("First".to_string());
    let (after, outline) = rebuild(&runtime);
    assert_eq!(
        after.roots[0].children[0].id, tab_id,
        "the tab keeps its identity"
    );
    assert_eq!(
        after.roots[0].children[0].semantics.label.as_deref(),
        Some("First")
    );
    assert_eq!(
        after.roots[0].children[0].children[0].id, close_id,
        "the close button keeps its identity"
    );
    assert_eq!(
        after.roots[0].children[0].children[0]
            .semantics
            .label
            .as_deref(),
        Some("Close First"),
        "the close button follows the header"
    );
    assert_eq!(outline[3].1, "Doc 1", "order is unchanged");

    items[1].set_header("Renamed".to_string());
    items[1].set_closable(false);
    let (_, outline) = rebuild(&runtime);
    let outline: Vec<_> = outline
        .into_iter()
        .map(|(role, label, _, depth)| (role, label, depth))
        .collect();
    assert_eq!(
        outline,
        vec![
            (AccessibilityRole::TabList, String::new(), 0),
            (AccessibilityRole::Tab, "First".to_string(), 1),
            (AccessibilityRole::Button, "Close First".to_string(), 2),
            (AccessibilityRole::Tab, "Renamed".to_string(), 1),
            (AccessibilityRole::StaticText, "page-0".to_string(), 1),
        ]
    );

    view.set_children(vec![items[1].clone(), items[0].clone()]);
    view.set_selected_index(1);
    let (_, reordered) = rebuild(&runtime);
    assert_eq!(reordered[1].1, "Renamed");
    assert_eq!(reordered[2].1, "First");
    assert_eq!(
        reordered.last().map(|entry| entry.1.as_str()),
        Some("page-0")
    );
}

/// Issue #359: adding and removing items after the first rebuild adds and removes their tabs,
/// close buttons and pages; a removed item is no longer a logical child of the view.
#[test]
fn tabs_follow_items_added_and_removed_after_mount() {
    use elwindui_custom_controls::core::accessibility::{AccessibilityRole, AccessibilityRuntime};
    use elwindui_custom_controls::core::ui::{TextBlock, TextBlockExt};
    let (view, items, _, _) = accessible_tab_view_with_items(2);
    view.set_selected_index(0);
    let root: Rc<dyn UIElementExt> = view.clone();
    let size = Size {
        width: 600.0,
        height: 300.0,
    };
    let runtime = AccessibilityRuntime::new();
    let tab_labels = |runtime: &AccessibilityRuntime| {
        layout_root(&root, size);
        let snapshot = runtime.rebuild(&root);
        let mut outline = Vec::new();
        semantic_outline(&snapshot.roots, 0, &mut outline);
        outline
            .into_iter()
            .filter(|entry| entry.0 == AccessibilityRole::Tab)
            .map(|entry| entry.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(tab_labels(&runtime), ["Doc 0", "Doc 1"]);

    let added = CustomTabViewItem::new_item();
    added.set_header("Doc 2".to_string());
    let page = TextBlock::new();
    page.set_text("page-2");
    added.set_content(page as Rc<dyn UIElementExt>);
    view.append_child(added.clone());
    view.set_selected_index(2);
    assert_eq!(tab_labels(&runtime), ["Doc 0", "Doc 1", "Doc 2"]);
    let snapshot = runtime.rebuild(&root);
    assert!(find_node_id(&snapshot.roots, AccessibilityRole::StaticText, "page-2").is_some());
    assert!(find_node_id(&snapshot.roots, AccessibilityRole::Button, "Close Doc 2").is_some());
    let view_node: Rc<dyn UIElementExt> = view.clone();
    assert!(
        added
            .parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &view_node)),
        "an added item is adopted by the view"
    );

    let removed = view.remove_child(0).expect("item 0");
    view.set_selected_index(0);
    assert_eq!(tab_labels(&runtime), ["Doc 1", "Doc 2"]);
    let snapshot = runtime.rebuild(&root);
    assert!(find_node_id(&snapshot.roots, AccessibilityRole::Button, "Close Doc 0").is_none());
    assert!(
        removed.parent().is_none(),
        "a removed item leaves the view's logical children"
    );
    assert!(Rc::ptr_eq(&removed, &items[0]));
}

/// Issue #359: adopting items changes only their logical parent. Their visual parent stays the
/// strip, environment resolution still follows that visual parent, and a header press still
/// routes to selection.
#[test]
fn adopted_items_keep_visual_environment_and_pointer_routing() {
    use elwindui_custom_controls::core::environment::EnvironmentKey;
    struct ProbeKey;
    impl EnvironmentKey for ProbeKey {
        type Value = u32;
        fn default_value() -> u32 {
            0
        }
    }
    let (view, items, selections, _) = accessible_tab_view_with_items(2);
    view.set_selected_index(0);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 600.0,
            height: 300.0,
        },
    );
    let view_node: Rc<dyn UIElementExt> = view.clone();
    let item: Rc<dyn UIElementExt> = items[1].clone();
    assert!(
        item.parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &view_node))
    );
    let strip = item.visual_parent().expect("visual parent");
    assert!(
        !Rc::ptr_eq(&strip, &view_node),
        "the strip stays the visual parent"
    );

    // The item resolves the environment it was mounted with through its visual parent (the
    // strip); a value set on that environment is what the item sees.
    strip.effective_environment().set::<ProbeKey>(7);
    assert_eq!(
        item.effective_environment().get::<ProbeKey>(),
        7,
        "environment resolution still follows the visual parent"
    );

    click_center(&root, &item);
    assert_eq!(
        view.selected_index(),
        1,
        "a header press still selects through routing"
    );
    assert_eq!(*selections.borrow(), [1]);
}

/// Issue #288 E2E: like WinUI's TabView `ScrollDecreaseButton` / `ScrollIncreaseButton`, the
/// scroll buttons of an overflowing generic strip are accessible Buttons under the tab view, and
/// the one at its end reports `disabled`.
#[test]
fn overflow_scroll_buttons_are_accessible_buttons() {
    use elwindui_custom_controls::core::accessibility::AccessibilityRuntime;
    let (view, _, _) = add_view(6);
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(
        &root,
        Size {
            width: 300.0,
            height: 120.0,
        },
    );
    let snapshot = AccessibilityRuntime::new().rebuild(&root);
    let backward = find_button(&snapshot.roots, "Scroll tab list backward");
    let forward = find_button(&snapshot.roots, "Scroll tab list forward");
    assert!(backward.is_some(), "the backward scroll button is exposed");
    assert!(forward.is_some(), "the forward scroll button is exposed");
    fn find_state(
        nodes: &[elwindui_custom_controls::core::accessibility::AccessibilitySnapshotNode],
        label: &str,
    ) -> Option<bool> {
        nodes.iter().find_map(|node| {
            (node.semantics.label.as_deref() == Some(label))
                .then_some(node.semantics.state.disabled)
                .or_else(|| find_state(&node.children, label))
        })
    }
    assert_eq!(
        find_state(&snapshot.roots, "Scroll tab list backward"),
        Some(true)
    );
    assert_eq!(
        find_state(&snapshot.roots, "Scroll tab list forward"),
        Some(false)
    );
}

/// Runs the pending layout only when it is flushed.
struct FlushingHost(std::rc::Weak<dyn UIElementExt>, Size);

impl elwindui_core::ui::RelayoutHost for FlushingHost {
    fn request_relayout(&self, _: u64, _: elwindui_core::ui::InvalidationKind) {}
    fn flush_interactive_relayout(&self) {
        if let Some(root) = self.0.upgrade() {
            layout_root(&root, self.1);
        }
    }
}

/// The release that closes a tab may come before the layout an application change asked for.
#[test]
fn a_tab_is_closed_while_layout_is_pending() {
    let size = Size {
        width: 400.0,
        height: 120.0,
    };
    for from_right in [9.0, 1.0] {
        let (view, _, _) = add_view(2);
        view.set_close_button_presentation(CloseButtonPresentation::Always);
        let closed = Rc::new(RefCell::new(0));
        let count = closed.clone();
        view.set_on_close_request(Box::new(move |_| *count.borrow_mut() += 1));
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(&root, size);
        root.set_invalidate_host(Some(Rc::new(FlushingHost(Rc::downgrade(&root), size))));
        let close: Rc<dyn UIElementExt> = view.tab_items()[1].close_button();
        let origin = absolute_offset(&close);
        let position = Point {
            x: origin.x + close.arranged_width().unwrap() - from_right,
            y: origin.y + close.arranged_height().unwrap() / 2.0,
        };
        let event = PointerEventArgs {
            position,
            screen_position: None,
            button: Some(MouseButton::Left),
            modifiers: KeyModifiers::default(),
        };
        for name in ["on_pointer_pressed", "on_pointer_released"] {
            // Every offset up to the root is gone until the next layout.
            let mut node = Some(close.clone());
            while let Some(element) = node {
                element.invalidate_measure();
                node = element.visual_parent();
            }
            dispatch_routed(&close, name, &event, &RoutedEventArgs::default());
        }
        assert_eq!(*closed.borrow(), 1, "{from_right}");
    }
}

/// An application that turns columns into rows before the next layout: the key acts on the coming
/// axis, as it does once that layout has run.
#[test]
fn a_key_on_an_auto_splitter_follows_the_pending_layout() {
    const SIZE: Size = Size {
        width: 300.0,
        height: 300.0,
    };
    let star = || GridLength::Star(1.0);
    for (key, resizes) in [(Key::Down, true), (Key::Right, false)] {
        for settled in [true, false] {
            let grid = Grid::new();
            grid.set_rows(vec![star()]);
            grid.set_columns(vec![star(), GridLength::Fixed(8.0), star()]);
            let splitter = CustomGridSplitter::new_splitter();
            splitter.set_resize_direction(GridResizeDirection::Auto);
            splitter.set_resize_behavior(GridResizeBehavior::PreviousAndNext);
            splitter.set_keyboard_increment(10.0);
            splitter.set_attached("Grid", "column", 1i32);
            grid.children().add(splitter.clone());
            let root: Rc<dyn UIElementExt> = grid.clone();
            layout_root(&root, SIZE);
            root.set_invalidate_host(Some(Rc::new(FlushingHost(Rc::downgrade(&root), SIZE))));

            let rows = vec![star(), GridLength::Fixed(8.0), star()];
            grid.set_columns(vec![star()]);
            grid.set_rows(rows.clone());
            splitter.set_attached("Grid", "column", 0i32);
            splitter.set_attached("Grid", "row", 1i32);
            splitter.invalidate_measure();
            if settled {
                layout_root(&root, SIZE);
            }
            let target: Rc<dyn UIElementExt> = splitter;
            let event = KeyEventArgs {
                key,
                modifiers: KeyModifiers::default(),
                is_repeat: false,
            };
            dispatch_routed(&target, "on_key_down", &event, &RoutedEventArgs::default());
            assert_eq!(*grid.rows.borrow() != rows, resizes, "{key:?} {settled}");
        }
    }
}

/// The right button pressed and released while the left one is held ends neither a tab drag nor a
/// press on a close button.
#[test]
fn another_button_does_not_end_a_left_button_gesture() {
    let size = Size {
        width: 400.0,
        height: 120.0,
    };
    let (view, _, _) = add_view(2);
    view.set_close_button_presentation(CloseButtonPresentation::Always);
    let (closed, completed) = (Rc::new(RefCell::new(0)), Rc::new(RefCell::new(0)));
    let count = closed.clone();
    view.set_on_close_request(Box::new(move |_| *count.borrow_mut() += 1));
    let count = completed.clone();
    view.set_on_tab_drag_completed(Box::new(move |_| *count.borrow_mut() += 1));
    let root: Rc<dyn UIElementExt> = view.clone();
    layout_root(&root, size);
    let tab: Rc<dyn UIElementExt> = view.tab_items()[1].clone();
    let close: Rc<dyn UIElementExt> = view.tab_items()[1].close_button();
    let dispatcher = elwindui_custom_controls::core::input::PointerDispatcher::new();
    let focus = elwindui_custom_controls::core::focus::FocusTracker::new();
    let down = RawPointerEventKind::Pressed;
    let up = RawPointerEventKind::Released;
    for (target, inset, distance, done) in
        [(&tab, 12.0, 30.0, &completed), (&close, 8.0, 0.0, &closed)]
    {
        layout_root(&root, size);
        let origin = absolute_offset(target);
        let start = Point {
            x: origin.x + inset,
            y: origin.y + 12.0,
        };
        let end = Point {
            x: start.x + distance,
            ..start
        };
        for (kind, point) in [
            (down(MouseButton::Left), start),
            (RawPointerEventKind::Moved, end),
            (down(MouseButton::Right), end),
            (up(MouseButton::Right), end),
        ] {
            dispatcher.handle(&root, &focus, raw_pointer(kind, point, 0.0));
        }
        assert_eq!(*done.borrow(), 0);
        dispatcher.handle(&root, &focus, raw_pointer(up(MouseButton::Left), end, 0.0));
        assert_eq!(*done.borrow(), 1);
    }
}
