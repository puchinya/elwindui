use super::core::base::{Rect, Size};
use super::core::input::{
    FocusState, Key, KeyEventArgs, PointerEventArgs, PointerWheelEventArgs, RoutedEventArgs,
};
use super::core::ui::{
    ControlExt as _, DynamicChild, LayoutExt as _, LazyItemIdentity, LazyItemsSource, UIElementExt,
    as_lazy_items, release_input_in_subtree, unmount_region_subtree,
};
use super::list_rows::{ListRow, ListScrollBar, ListViewport, RowPresentation, SCROLL_BAR_WIDTH};
use super::row_window::{RowHeights, RowWindow, ScrollPosition, row_window, thumb};
use super::{ListSelectionMode, weak_self_from_visual_owner};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

/// Rows an unbounded-height list asks to show (never all of them).
const UNBOUNDED_ROWS: usize = 10;
/// Passes one Measure may take when a selection callback changes the list again.
const MAX_MEASURE_PASSES: usize = 4;

/// A run of rows from one child: a `for` region's items, or one ordinary element.
struct Segment {
    child: Rc<dyn UIElementExt>,
    source: Option<LazyItemsSource>,
    start: usize,
    rows: usize,
}

#[derive(Default)]
struct Segments {
    list: Vec<Segment>,
    count: usize,
}

/// Identity of what a row shows, which survives a change of the items.
struct RowKey {
    child: Rc<dyn UIElementExt>,
    item: Option<ItemKey>,
}

struct ItemKey {
    source: LazyItemsSource,
    index: usize,
    identity: Option<LazyItemIdentity>,
}

/// Where a row went when the items changed.
#[derive(Debug, PartialEq)]
enum Moved {
    To(usize),
    Gone,
    /// The item has no identity, so only its number is meaningful.
    Unknown,
}

impl Segments {
    fn new(children: Vec<Rc<dyn UIElementExt>>) -> Self {
        let mut count = 0;
        let list = children
            .into_iter()
            .map(|child| {
                let lazy = as_lazy_items(&child).map(|items| items.source());
                let (source, rows) = match lazy {
                    Some(source) => {
                        let rows = source
                            .as_ref()
                            .map_or(0, |source| source.len() * source.children_per_item());
                        (source, rows)
                    }
                    None => (None, 1),
                };
                let start = count;
                count += rows;
                Segment {
                    child,
                    source,
                    start,
                    rows,
                }
            })
            .collect();
        Self { list, count }
    }

    /// The segment, item and element-within-the-item of `row`.
    fn locate(&self, row: usize) -> Option<(&Segment, usize, usize)> {
        if row >= self.count {
            return None;
        }
        let index = self
            .list
            .partition_point(|segment| segment.start + segment.rows <= row);
        let segment = self.list.get(index)?;
        let offset = row - segment.start;
        let per_item = segment.per_item();
        Some((segment, offset / per_item, offset % per_item))
    }

    /// The key of `row`'s item, and which of the item's elements `row` is.
    fn key(&self, row: usize) -> Option<(RowKey, usize)> {
        let (segment, item, element) = self.locate(row)?;
        Some((
            RowKey {
                child: Rc::clone(&segment.child),
                item: segment.source.as_ref().map(|source| ItemKey {
                    source: source.clone(),
                    index: item,
                    identity: source.identity(item),
                }),
            },
            element,
        ))
    }

    /// The first row of the item `key` names.
    fn find(&self, key: &RowKey) -> Moved {
        let segment = self
            .list
            .iter()
            .find(|segment| Rc::ptr_eq(&segment.child, &key.child));
        let Some(item) = &key.item else {
            return segment.map_or(Moved::Gone, |segment| Moved::To(segment.start));
        };
        let gone = if item.identity.is_some() {
            Moved::Gone
        } else {
            Moved::Unknown
        };
        let Some((segment, source)) =
            segment.and_then(|segment| Some((segment, segment.source.as_ref()?)))
        else {
            return gone;
        };
        let index = if source.is_same(&item.source) {
            Some(item.index)
        } else {
            item.identity.as_ref().and_then(|identity| {
                // An unmoved item answers without a search, and keeps duplicates apart.
                if source.identity(item.index).as_ref() == Some(identity) {
                    Some(item.index)
                } else {
                    source.position(identity)
                }
            })
        };
        index.map_or(gone, |index| {
            Moved::To(segment.start + index * segment.per_item())
        })
    }

    /// Where `row` of `previous` is now.
    fn follow(&self, previous: &Segments, row: usize) -> Moved {
        match previous.key(row) {
            Some((key, element)) => match self.find(&key) {
                Moved::To(first) => Moved::To(first + element),
                other => other,
            },
            None => Moved::Unknown,
        }
    }
}

impl Segment {
    fn per_item(&self) -> usize {
        self.source
            .as_ref()
            .map_or(1, |source| source.children_per_item().max(1))
    }
}

/// One row, named by what it shows rather than by its number.
struct RowTarget {
    key: RowKey,
    element: usize,
    /// Its number when the target was taken.
    row: usize,
}

/// The realized rows of one item.
struct BuiltItem {
    key: RowKey,
    rows: Vec<Rc<ListRow>>,
    /// Keeps the item's subscriptions exactly as long as its rows.
    _built: Option<DynamicChild<dyn UIElementExt>>,
}

/// Scroll, realization and row bookkeeping of one list. No `RefCell` here is borrowed while
/// application code (a row builder, a callback) runs.
#[derive(Default)]
// `pub` only lets the component macro name the state type; the module is private.
pub struct ListState {
    viewport: RefCell<Option<Rc<ListViewport>>>,
    scroll_bar: RefCell<Option<Rc<ListScrollBar>>>,
    segments: RefCell<Segments>,
    /// The children or a region's items changed since `segments` was built.
    items_changed: Cell<bool>,
    /// `selected_index` was assigned since the last layout, so it names a row of the new items.
    selection_assigned: Cell<bool>,
    /// The control itself is assigning `selected_index`.
    selecting: Cell<bool>,
    /// Realized items by first row.
    built: RefCell<BTreeMap<usize, BuiltItem>>,
    /// Rows of fixed elements outside the realized range. The application owns those elements,
    /// so they are detached rather than unmounted.
    parked: RefCell<Vec<BuiltItem>>,
    heights: RefCell<RowHeights>,
    position: Cell<ScrollPosition>,
    window: Cell<RowWindow>,
    reveal: Cell<Option<usize>>,
    /// `selected_index` and `item_height` as of the last property update.
    selected: Cell<Option<usize>>,
    item_height: Cell<Option<f32>>,
    /// The row keyboard input moves from.
    current: Cell<Option<usize>>,
    keyboard_focus: Cell<bool>,
    viewport_height: Cell<f32>,
    /// The arranged height, when it differs from what Measure assumed for `last_available`.
    arranged_height: Cell<Option<f32>>,
    last_available: Cell<Option<Size>>,
    last_desired: Cell<Size>,
    measuring: Cell<bool>,
    measure_again: Cell<bool>,
    /// The control was unmounted.
    released: Cell<bool>,
}

/// Leaves the measuring state, also when a row builder panics.
struct Measuring<'a>(&'a Cell<bool>);

impl Drop for Measuring<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// A vertically scrolling list that builds only the rows it shows (plus four on each side).
///
/// Every child is one row, and a `for` region's items are built on demand, so thousands of items
/// cost no more than the visible ones. A row that leaves the realized range is unmounted and
/// discarded: keep state that must survive scrolling in the item, not in the row.
#[elwindui::component(inherits Control)]
#[content(children, lazy)]
pub struct CustomListView {
    #[prop(default = Vec::new())]
    children: Vec<Rc<dyn elwindui::core::ui::UIElementExt>>,
    // Fixed row height in logical pixels; `None` sizes each row to its content.
    #[prop(default = None)]
    item_height: Option<f32>,
    // Draws a separator line between rows.
    #[prop(default = true)]
    show_separators: bool,
    #[prop(default = crate::ListSelectionMode::Single)]
    selection_mode: crate::ListSelectionMode,
    // The selected row, counting every row including fixed ones.
    #[prop(default = None)]
    #[two_way]
    selected_index: Option<usize>,
    // A row was tapped, or Enter was pressed on the current row.
    on_item_click: fn(usize),
    // The control changed the selection. Assigning `selected_index` does not call it.
    on_selection_changed: fn(Option<usize>),
    #[environment(foreground)]
    palette_foreground: elwindui::core::theme::BrushStyle,
    #[environment(separator)]
    separator: elwindui::core::theme::BrushStyle,
    #[state(default = Rc::new(ListState::default()))]
    list_state: Rc<ListState>,
    #[state(default = None)]
    selected_index_callback: Option<Rc<dyn Fn(Option<usize>)>>,
    #[state(default = None)]
    item_click_callback: Option<Rc<dyn Fn(usize)>>,
    #[state(default = None)]
    selection_changed_callback: Option<Rc<dyn Fn(Option<usize>)>>,
    template: template_view!(|this: Self| {
        on_mount {
            this.set_tab_stop(true);
            this.as_ui_element().skips_descendant_tab_stops.set(true);
            this.bind_input();
            this.release_with_control();
            super::support::follow_platform_appearance(this.as_ref(), CustomListView::repaint);
        }
        on_update(children, item_height, show_separators, selection_mode, selected_index, palette_foreground, separator) {
            this.properties_updated();
        }
        Grid {
            rows: [elwindui::core::layout::GridLength::Star(1.0)]
            columns: [elwindui::core::layout::GridLength::Star(1.0)]
        }
    }),
}

#[elwindui::component]
impl CustomListView {
    /// The whole list takes the pointer, so the wheel works over empty space too.
    #[overrides]
    fn hit_test_content(&self) -> bool {
        true
    }

    #[overrides]
    fn on_apply_template(&self) {
        self.install_viewport();
    }

    #[overrides]
    fn accessibility_intrinsic_semantics(
        &self,
    ) -> Option<super::core::accessibility::AccessibilitySemantics> {
        use super::core::accessibility::{AccessibilityRole, AccessibilitySemantics};
        Some(AccessibilitySemantics::new(AccessibilityRole::List))
    }
}

impl CustomListView {
    /// Scrolls as little as possible so that row `index` is fully visible. An index past the end
    /// scrolls to the last row.
    pub fn scroll_to_index(&self, index: usize) {
        self.list_state().reveal.set(Some(index));
        self.invalidate_rows();
    }

    /// Registers the callback of user-driven TwoWay `selected_index` changes.
    pub fn set_on_selected_index_change(&self, callback: Box<dyn Fn(Option<usize>)>) {
        self.set_selected_index_callback(Some(Rc::from(callback)));
    }

    /// Registers the row click callback.
    pub fn set_on_item_click(&self, callback: Box<dyn Fn(usize)>) {
        self.set_item_click_callback(Some(Rc::from(callback)));
    }

    /// Registers the selection-changed callback.
    pub fn set_on_selection_changed(&self, callback: Box<dyn Fn(Option<usize>)>) {
        self.set_selection_changed_callback(Some(Rc::from(callback)));
    }

    // --- Items -------------------------------------------------------------------------------

    /// Applies a property change. A view has one `on_update`, so what changed is found by
    /// comparing with the state the rows were last laid out for.
    fn properties_updated(&self) {
        let state = self.list_state();
        let children = self.children();
        let same_children = {
            let segments = state.segments.borrow();
            segments.list.len() == children.len()
                && segments
                    .list
                    .iter()
                    .zip(&children)
                    .all(|(segment, child)| Rc::ptr_eq(&segment.child, child))
        };
        if !same_children {
            self.items_changed();
        }
        if state.item_height.replace(self.item_height()) != self.item_height() {
            self.invalidate_rows();
        }
        if state.selected.replace(self.selected_index()) != self.selected_index() {
            self.selection_assigned();
        }
        self.present_rows();
        self.repaint();
    }

    fn items_changed(&self) {
        self.list_state().items_changed.set(true);
        self.invalidate_rows();
    }

    fn invalidate_rows(&self) {
        let state = self.list_state();
        // Core ignores an invalidation of an element that is measuring itself.
        state.measure_again.set(true);
        let viewport = state.viewport.borrow().clone();
        if let Some(viewport) = viewport {
            viewport.invalidate_measure();
        }
    }

    /// Adopts changed items: realized rows, scroll position, current row and selection follow
    /// their items. Returns the selection to report when the change moved or removed it.
    fn adopt_items(&self) -> Option<Option<usize>> {
        let state = self.list_state();
        let assigned = state.selection_assigned.replace(false);
        if !state.items_changed.replace(false) {
            return None;
        }
        let segments = Segments::new(self.children());
        let weak: Weak<CustomListView> = weak_self_from_visual_owner(self);
        for segment in &segments.list {
            if let Some(items) = as_lazy_items(&segment.child) {
                let weak = weak.clone();
                items.set_changed_handler(Some(Rc::new(move || {
                    let list: Option<Rc<CustomListView>> = weak.upgrade();
                    if let Some(list) = list {
                        list.items_changed();
                    }
                })));
            }
        }
        let count = segments.count;
        let previous = state.segments.replace(segments);
        let segments = state.segments.borrow();
        for segment in &previous.list {
            let kept = segments
                .list
                .iter()
                .any(|current| Rc::ptr_eq(&current.child, &segment.child));
            if !kept && let Some(items) = as_lazy_items(&segment.child) {
                items.set_changed_handler(None);
            }
        }

        // Keep the first visible item in place, except at the very top, where new items appear.
        let position = state.position.get();
        if position != ScrollPosition::default()
            && let Moved::To(index) = segments.follow(&previous, position.index)
        {
            state.position.set(ScrollPosition { index, ..position });
        }
        if let Some(current) = state.current.get() {
            state
                .current
                .set(match segments.follow(&previous, current) {
                    Moved::To(index) => Some(index),
                    Moved::Gone => None,
                    Moved::Unknown => (current < count).then_some(current),
                });
        }
        let selected = self.selected_index();
        let selection = match selected {
            Some(index) if !assigned && self.is_selectable() => {
                match segments.follow(&previous, index) {
                    Moved::To(index) => Some(index),
                    Moved::Gone => None,
                    Moved::Unknown => selected,
                }
            }
            _ => selected,
        };

        // Re-file the realized rows under their new numbers.
        let old_order: Vec<_> = state.built.take().into_iter().collect();
        let mut kept = BTreeMap::new();
        let mut kept_heights = Vec::new();
        let mut dropped = Vec::new();
        let mut previous_first = None;
        let mut reordered = false;
        for (old_first, item) in old_order {
            match segments.find(&item.key) {
                Moved::To(first) if !kept.contains_key(&first) => {
                    reordered |= previous_first.is_some_and(|previous| first < previous);
                    previous_first = Some(first);
                    let heights = state.heights.borrow();
                    for offset in 0..item.rows.len() {
                        kept_heights.push((first + offset, heights.height(old_first + offset)));
                    }
                    let item = BuiltItem {
                        key: segments.key(first).map_or(item.key, |(key, _)| key),
                        ..item
                    };
                    kept.insert(first, item);
                }
                _ => dropped.push(item),
            }
        }
        let parked: Vec<_> = state.parked.take();
        let (still_parked, retired): (Vec<_>, Vec<_>) = parked
            .into_iter()
            .partition(|item| matches!(segments.find(&item.key), Moved::To(_)));
        drop(segments);
        *state.parked.borrow_mut() = still_parked;
        {
            let mut heights = state.heights.borrow_mut();
            heights.reset(count);
            for (row, height) in kept_heights {
                heights.record(row, height);
            }
        }
        let viewport = state.viewport.borrow().clone();
        if reordered && let Some(viewport) = &viewport {
            let visuals = &viewport.as_ui_element().visual_collection;
            let rows: Vec<Rc<dyn UIElementExt>> = kept
                .values()
                .flat_map(|item: &BuiltItem| item.rows.iter())
                .map(|row| row.clone() as Rc<dyn UIElementExt>)
                .collect();
            for row in &rows {
                visuals.remove(row);
            }
            for (index, row) in rows.into_iter().enumerate() {
                visuals.insert(index, row);
            }
        }
        *state.built.borrow_mut() = kept;
        for item in dropped.into_iter().chain(retired) {
            self.discard(item);
        }
        (selection != selected).then_some(selection)
    }

    // --- Realization -------------------------------------------------------------------------

    fn built_row(&self, row: usize) -> Option<Rc<ListRow>> {
        let state = self.list_state();
        let built = state.built.borrow();
        let (first, item) = built.range(..=row).next_back()?;
        item.rows.get(row - first).cloned()
    }

    /// The container of `row`, building its item when needed.
    fn realize(&self, row: usize) -> Option<Rc<ListRow>> {
        if let Some(built) = self.built_row(row) {
            return Some(built);
        }
        let state = self.list_state();
        if state.released.get() {
            return None;
        }
        let list: Rc<CustomListView> = weak_self_from_visual_owner(self).upgrade()?;
        let viewport = state.viewport.borrow().clone()?;
        let (key, element) = state.segments.borrow().key(row)?;
        let first = row - element;
        let visual_index = state
            .built
            .borrow()
            .range(..first)
            .map(|(_, item)| item.rows.len())
            .sum::<usize>();
        let visuals = &viewport.as_ui_element().visual_collection;

        let parked = {
            let mut parked = state.parked.borrow_mut();
            parked
                .iter()
                .position(|item| Rc::ptr_eq(&item.key.child, &key.child))
                .map(|index| parked.remove(index))
        };
        let item = if let Some(item) = parked {
            for (offset, row) in item.rows.iter().enumerate() {
                visuals.insert(visual_index + offset, row.clone());
            }
            item
        } else {
            // Application code: builds the item's elements.
            let (built, contents, rows) = match &key.item {
                None => (None, vec![Rc::clone(&key.child)], 1),
                Some(item) => {
                    let built = item.source.build(item.index);
                    let contents = built
                        .as_ref()
                        .map(DynamicChild::children)
                        .unwrap_or_default();
                    (built, contents, item.source.children_per_item().max(1))
                }
            };
            let mut contents = contents.into_iter();
            let rows = (0..rows)
                .map(|offset| {
                    let row = ListRow::new();
                    row.attach(&list);
                    visuals.insert(visual_index + offset, row.clone());
                    if let Some(content) = contents.next() {
                        row.set_content(content);
                    }
                    row
                })
                .collect();
            BuiltItem {
                key,
                rows,
                _built: built,
            }
        };
        if state.released.get() {
            // The item's elements removed the list while they were built.
            self.discard(item);
            return None;
        }
        let container = item.rows.get(element).cloned();
        state.built.borrow_mut().insert(first, item);
        container
    }

    /// Unmounts an item's rows. A fixed element that is still a child only leaves the tree.
    fn discard(&self, item: BuiltItem) {
        let state = self.list_state();
        let viewport = state.viewport.borrow().clone();
        for row in &item.rows {
            let row: Rc<dyn UIElementExt> = row.clone();
            // While the row can still reach its host: a press must not outlive the row's place in
            // the tree, also when a fixed element is only parked.
            release_input_in_subtree(&row);
            if let Some(viewport) = &viewport {
                viewport.as_ui_element().visual_collection.remove(&row);
            }
        }
        let park = item.key.item.is_none()
            && matches!(state.segments.borrow().find(&item.key), Moved::To(_));
        if park {
            state.parked.borrow_mut().push(item);
            return;
        }
        for row in &item.rows {
            unmount_region_subtree(&(row.clone() as Rc<dyn UIElementExt>));
        }
    }

    /// Discards every item with no row in `keep`.
    fn discard_outside(&self, keep: &std::ops::Range<usize>) {
        let state = self.list_state();
        let outside: Vec<BuiltItem> = {
            let mut built = state.built.borrow_mut();
            let firsts: Vec<usize> = built
                .iter()
                .filter(|(first, item)| {
                    **first >= keep.end || **first + item.rows.len() <= keep.start
                })
                .map(|(first, _)| *first)
                .collect();
            firsts
                .iter()
                .filter_map(|first| built.remove(first))
                .collect()
        };
        for item in outside {
            self.discard(item);
        }
    }

    // --- Layout ------------------------------------------------------------------------------

    pub(crate) fn measure_rows(&self, available: Size) -> Size {
        let state = self.list_state();
        if state.measuring.replace(true) {
            // Building or removing a row relaid out synchronously; the pass in progress wins.
            return state.last_desired.get();
        }
        let _measuring = Measuring(&state.measuring);
        for _ in 0..MAX_MEASURE_PASSES {
            state.measure_again.set(false);
            let selection = self.adopt_items();
            let desired = self.measure_window(available);
            state.last_desired.set(desired);
            if let Some(selection) = selection {
                self.change_selection(selection);
            }
            if !state.measure_again.get() {
                break;
            }
        }
        state.last_desired.get()
    }

    fn measure_window(&self, available: Size) -> Size {
        let state = self.list_state();
        let count = state.segments.borrow().count;
        let previous = state.last_available.replace(Some(available));
        if previous != Some(available) {
            state.arranged_height.set(None);
        }
        let fixed = {
            let mut heights = state.heights.borrow_mut();
            heights.set_fixed(self.item_height());
            if previous.is_some_and(|previous| previous.width != available.width) {
                heights.reset(count);
            }
            heights.fixed()
        };
        let row_size = Size {
            width: available.width,
            height: fixed.unwrap_or(f32::INFINITY),
        };
        let mut widest = 0.0f32;
        let mut measure_row = |index: usize| {
            let size = self.realize(index).map(|row| {
                row.measure(row_size);
                row.measured_size().unwrap_or_default()
            });
            let size = size.unwrap_or_default();
            widest = widest.max(size.width);
            state.heights.borrow_mut().record(index, size.height)
        };

        let natural = if available.height.is_finite() {
            available.height
        } else {
            (0..count.min(UNBOUNDED_ROWS))
                .map(|index| {
                    let known = state.heights.borrow().known(index);
                    known.unwrap_or_else(|| measure_row(index))
                })
                .sum()
        };
        let viewport = state.arranged_height.get().unwrap_or(natural);
        let window = row_window(
            count,
            viewport,
            state.position.get(),
            state.reveal.take(),
            &|index| self.built_row(index).is_some(),
            &mut measure_row,
        );
        let realized = window.realized(count);
        for index in realized.clone() {
            measure_row(index);
        }
        self.discard_outside(&realized);
        state.position.set(window.position);
        state.window.set(window);
        state.viewport_height.set(viewport);
        self.present_rows();
        let total = state.heights.borrow().total();
        Size {
            width: if available.width.is_finite() {
                widest.min(available.width)
            } else {
                widest
            },
            height: if available.height.is_finite() {
                total.min(available.height)
            } else {
                natural
            },
        }
    }

    pub(crate) fn arrange_rows(&self, final_size: Size) {
        let state = self.list_state();
        let rows: Vec<(usize, Rc<ListRow>)> = state
            .built
            .borrow()
            .iter()
            .flat_map(|(first, item)| {
                item.rows
                    .iter()
                    .enumerate()
                    .map(move |(offset, row)| (first + offset, row.clone()))
            })
            .collect();
        let (placed, total) = {
            let heights = state.heights.borrow();
            let position = state.position.get();
            // Offsets relative to the first visible row, summed over the realized rows only.
            let above: f32 = rows
                .iter()
                .filter(|(index, _)| *index < position.index)
                .map(|(index, _)| heights.height(*index))
                .sum();
            let mut y = -position.into_row - above;
            let placed: Vec<(Rc<ListRow>, f32, f32)> = rows
                .into_iter()
                .map(|(index, row)| {
                    let height = heights.height(index);
                    let top = y;
                    y += height;
                    (row, top, height)
                })
                .collect();
            (placed, heights.total())
        };
        for (row, y, height) in placed {
            row.arrange(Rect {
                x: 0.0,
                y,
                width: final_size.width,
                height,
            });
        }
        let bar = state.scroll_bar.borrow().clone();
        if let Some(bar) = bar {
            let shown = self.scroll_thumb(final_size.height).is_some();
            let width = if shown { SCROLL_BAR_WIDTH } else { 0.0 };
            bar.measure(Size {
                width,
                height: final_size.height,
            });
            bar.arrange(Rect {
                x: final_size.width - width,
                y: 0.0,
                width,
                height: if shown { final_size.height } else { 0.0 },
            });
            bar.invalidate_render();
        }
        let viewport = state.viewport_height.get();
        if (final_size.height - viewport).abs() > 0.5
            && total > final_size.height.min(viewport) + 0.5
        {
            // The parent gave another height than Measure assumed: choose the rows again.
            state.arranged_height.set(Some(final_size.height));
            self.invalidate_rows();
        }
    }

    /// Updates what each realized row shows besides its content.
    fn present_rows(&self) {
        let state = self.list_state();
        let count = state.segments.borrow().count;
        let selected = self
            .selected_index()
            .filter(|_| self.selection_mode() == ListSelectionMode::Single);
        let ringed = state
            .current
            .get()
            .filter(|_| state.keyboard_focus.get() && self.focus_state() != FocusState::Unfocused);
        let separators = self.show_separators();
        let rows: Vec<(usize, Rc<ListRow>)> = state
            .built
            .borrow()
            .iter()
            .flat_map(|(first, item)| {
                item.rows
                    .iter()
                    .enumerate()
                    .map(move |(offset, row)| (first + offset, row.clone()))
            })
            .collect();
        for (index, row) in rows {
            row.set_presentation(RowPresentation {
                index,
                selected: selected == Some(index),
                focus_ring: ringed == Some(index),
                separator: separators && index + 1 < count,
            });
        }
    }

    fn repaint(&self) {
        let state = self.list_state();
        let viewport = state.viewport.borrow().clone();
        if let Some(viewport) = viewport {
            for child in viewport.visual_children() {
                child.invalidate_render();
            }
        }
    }

    // --- Scrolling ---------------------------------------------------------------------------

    pub(crate) fn scroll_offset(&self) -> f32 {
        let state = self.list_state();
        let position = state.position.get();
        let heights = state.heights.borrow();
        heights.offset_of(position.index) + position.into_row
    }

    /// The thumb's offset and length in a track `track` long, or `None` when every row fits.
    pub(crate) fn scroll_thumb(&self, track: f32) -> Option<(f32, f32)> {
        let state = self.list_state();
        let total = state.heights.borrow().total();
        thumb(
            track,
            state.viewport_height.get(),
            total,
            self.scroll_offset(),
        )
    }

    fn scroll_to_offset(&self, offset: f32) {
        let state = self.list_state();
        let count = state.segments.borrow().count;
        let position = {
            let heights = state.heights.borrow();
            if offset >= heights.total() - state.viewport_height.get() {
                // Past the end: `row_window` aligns the last row with the bottom edge.
                ScrollPosition {
                    index: count,
                    into_row: 0.0,
                }
            } else {
                heights.position_at(offset)
            }
        };
        state.position.set(position);
        self.invalidate_rows();
    }

    /// Scrolls by `delta` logical pixels (positive: towards the end). Returns whether there was
    /// anything to scroll in that direction.
    fn scroll_by(&self, delta: f32) -> bool {
        let state = self.list_state();
        if !delta.is_finite() || !state.window.get().can_scroll(delta) {
            return false;
        }
        if delta.abs() > state.viewport_height.get() {
            self.scroll_to_offset(self.scroll_offset() + delta);
        } else {
            let mut position = state.position.get();
            position.into_row += delta;
            state.position.set(position);
            self.invalidate_rows();
        }
        true
    }

    pub(crate) fn scroll_page(&self, forward: bool) {
        let page = self.list_state().viewport_height.get();
        self.scroll_by(if forward { page } else { -page });
    }

    /// Moves a dragged thumb `delta` pixels from where it was at scroll offset `start`.
    pub(crate) fn drag_thumb(&self, track: f32, start: f32, delta: f32) {
        let state = self.list_state();
        let Some((_, length)) = self.scroll_thumb(track) else {
            return;
        };
        let travel = track - length;
        if travel > 0.0 {
            let range = state.heights.borrow().total() - state.viewport_height.get();
            self.scroll_to_offset((start + delta * range / travel).max(0.0));
        }
    }

    // --- Selection and input -----------------------------------------------------------------

    pub(crate) fn is_selectable(&self) -> bool {
        self.selection_mode() != ListSelectionMode::None
    }

    /// `selected_index` was assigned. A source assignment only shows the new selection.
    fn selection_assigned(&self) {
        let state = self.list_state();
        if !state.selecting.get() {
            state.selection_assigned.set(true);
            state.current.set(self.selected_index());
        }
    }

    /// Changes the selection on the control's own behalf and reports it.
    fn change_selection(&self, selection: Option<usize>) {
        let state = self.list_state();
        if self.selected_index() == selection {
            return;
        }
        state.selecting.set(true);
        self.set_selected_index(selection);
        state.selecting.set(false);
        self.present_rows();
        let selected = selection.and_then(|row| self.target(row));
        if let Some(callback) = self.selected_index_callback() {
            callback(selection);
        }
        // That callback may have changed the items. The next layout then reports where the
        // selection went, so its old number is not reported here.
        if selection.is_some() && selected.and_then(|target| self.current_row(&target)) != selection
        {
            return;
        }
        if let Some(callback) = self.selection_changed_callback() {
            callback(selection);
        }
    }

    /// Brings items changed since the last layout up to date before input uses row numbers. A
    /// selection callback may change them again, hence the bounded repeat.
    fn settle(&self) {
        for _ in 0..MAX_MEASURE_PASSES {
            if let Some(selection) = self.adopt_items() {
                self.change_selection(selection);
            }
            if !self.list_state().items_changed.get() {
                break;
            }
        }
    }

    /// What row `row` of the items as last adopted shows, to find it again with `current_row`.
    fn target(&self, row: usize) -> Option<RowTarget> {
        let state = self.list_state();
        let (key, element) = state.segments.borrow().key(row)?;
        Some(RowTarget { key, element, row })
    }

    /// The number `target` has in the current items, adopted or not; `None` once it is gone. Items
    /// without identity keep their number, as the selection does.
    fn current_row(&self, target: &RowTarget) -> Option<usize> {
        let segments = Segments::new(self.children());
        match segments.find(&target.key) {
            Moved::To(first) => Some(first + target.element),
            Moved::Gone => None,
            Moved::Unknown => Some(target.row).filter(|row| *row < segments.count),
        }
    }

    /// The number of a realized row, or `None` once the row has left the list.
    pub(crate) fn number_of(&self, row: &ListRow) -> Option<usize> {
        let state = self.list_state();
        let built = state.built.borrow();
        built.iter().find_map(|(first, item)| {
            let element = item
                .rows
                .iter()
                .position(|candidate| std::ptr::eq(&**candidate, row))?;
            Some(first + element)
        })
    }

    /// Selects `row` of the current items as the user would.
    fn select_row(&self, row: usize) {
        let state = self.list_state();
        state.current.set(Some(row));
        if self.is_selectable() {
            self.change_selection(Some(row));
        }
        self.present_rows();
    }

    /// What input on `row` is about, and the number it has once changed items are adopted. `None`
    /// when the item is gone. Every input that names a realized row goes through here: until the
    /// next layout, that row may stand for an item that has moved or left.
    fn resolve_row(&self, row: usize) -> Option<(RowTarget, usize)> {
        let target = self.target(row)?;
        self.settle();
        let row = self.current_row(&target)?;
        Some((target, row))
    }

    /// The accessibility selection of `row`: selects it without a click. Returns whether the row
    /// still stands for an item that can be selected.
    pub(crate) fn select_realized_row(&self, row: usize) -> bool {
        let Some((_, row)) = self.resolve_row(row) else {
            return false;
        };
        // Adopting the items may have run a callback that turned selection off.
        if !self.is_selectable() {
            return false;
        }
        self.select_row(row);
        true
    }

    /// A tap on `row`, or its accessibility activation: selects it, then reports the click.
    /// The selection callbacks may change the items: the click then names the same item's current
    /// row, and is dropped when the item is gone. Returns whether the row still stood for an item.
    pub(crate) fn activate_row(&self, row: usize) -> bool {
        let Some((target, row)) = self.resolve_row(row) else {
            return false;
        };
        self.select_row(row);
        if let Some(row) = self.current_row(&target) {
            self.click_row(row);
        }
        true
    }

    fn click_row(&self, row: usize) {
        if let Some(callback) = self.item_click_callback() {
            callback(row);
        }
    }

    /// The row one viewport away from `from`.
    fn page_row(&self, from: usize, forward: bool, count: usize) -> usize {
        let state = self.list_state();
        let heights = state.heights.borrow();
        let mut remaining = state.viewport_height.get() - heights.height(from);
        let mut row = from;
        loop {
            let next = if forward {
                row + 1
            } else {
                row.wrapping_sub(1)
            };
            if next >= count {
                return row;
            }
            remaining -= heights.height(next);
            if remaining < 0.0 {
                // Always move, even when a row is taller than the viewport.
                return if row == from { next } else { row };
            }
            row = next;
        }
    }

    fn key_down(&self, event: &KeyEventArgs) -> bool {
        let modifiers = event.modifiers;
        if modifiers.control || modifiers.alt || modifiers.meta {
            return false;
        }
        self.settle();
        let state = self.list_state();
        let count = state.segments.borrow().count;
        if count == 0 {
            return false;
        }
        let last = count - 1;
        let current = state
            .current
            .get()
            .or(self.selected_index())
            .filter(|current| *current < count);
        let target = match event.key {
            Key::Up => current.map_or(0, |row| row.saturating_sub(1)),
            Key::Down => current.map_or(0, |row| (row + 1).min(last)),
            Key::PageUp => current.map_or(0, |row| self.page_row(row, false, count)),
            Key::PageDown => current.map_or(0, |row| self.page_row(row, true, count)),
            Key::Home => 0,
            Key::End => last,
            Key::Space => {
                let Some(row) = current.filter(|_| self.is_selectable()) else {
                    return false;
                };
                self.select_row(row);
                return true;
            }
            Key::Enter => {
                let Some(row) = current else { return false };
                self.click_row(row);
                return true;
            }
            _ => return false,
        };
        state.keyboard_focus.set(true);
        self.scroll_to_index(target);
        self.select_row(target);
        true
    }

    fn bind_input(&self) {
        let weak: Weak<CustomListView> = weak_self_from_visual_owner(self);
        self.register_routed_handler::<PointerWheelEventArgs>(
            "on_pointer_wheel_changed",
            Box::new(move |event, routed: &RoutedEventArgs| {
                let list: Option<Rc<CustomListView>> = weak.upgrade();
                if let Some(list) = list
                    && !routed.handled.get()
                    && list.scroll_by(-event.delta_y)
                {
                    routed.handled.set(true);
                }
            }),
        );
        let weak: Weak<CustomListView> = weak_self_from_visual_owner(self);
        self.register_routed_handler::<KeyEventArgs>(
            "on_key_down",
            Box::new(move |event, routed: &RoutedEventArgs| {
                let list: Option<Rc<CustomListView>> = weak.upgrade();
                if let Some(list) = list
                    && !routed.handled.get()
                    && list.key_down(event)
                {
                    routed.handled.set(true);
                }
            }),
        );
        let weak: Weak<CustomListView> = weak_self_from_visual_owner(self);
        self.register_routed_handler::<PointerEventArgs>(
            "on_pointer_pressed",
            Box::new(move |_, _| {
                let list: Option<Rc<CustomListView>> = weak.upgrade();
                if let Some(list) = list {
                    // The list is the tab stop, not its rows. Focusable content that just took
                    // the focus keeps it.
                    if !focus_is_within(&(list.clone() as Rc<dyn UIElementExt>)) {
                        list.focus();
                    }
                    list.list_state().keyboard_focus.set(false);
                    list.present_rows();
                }
            }),
        );
        for (name, focused) in [("on_got_focus", true), ("on_lost_focus", false)] {
            let weak: Weak<CustomListView> = weak_self_from_visual_owner(self);
            self.register_routed_handler::<()>(
                name,
                Box::new(move |_, _| {
                    let list: Option<Rc<CustomListView>> = weak.upgrade();
                    if let Some(list) = list {
                        list.list_state().keyboard_focus.set(focused);
                        list.present_rows();
                    }
                }),
            );
        }
    }

    // --- Template ----------------------------------------------------------------------------

    fn install_viewport(&self) {
        let Some(root) = self.visual_children().into_iter().next() else {
            return;
        };
        let Some(grid) = root.as_any().downcast_ref::<super::core::ui::Grid>() else {
            return;
        };
        let state = self.list_state();
        let weak: Weak<CustomListView> = weak_self_from_visual_owner(self);
        let viewport = ListViewport::new();
        viewport.set_clip_to_bounds(Some(true));
        viewport.set_list(weak.clone());
        let bar = ListScrollBar::new();
        bar.attach(weak);
        viewport.as_ui_element().visual_collection.add(bar.clone());
        // Rows built for a replaced template were unmounted with it.
        let stale = state.built.take();
        *state.viewport.borrow_mut() = Some(viewport.clone());
        *state.scroll_bar.borrow_mut() = Some(bar);
        drop(stale);
        state.items_changed.set(true);
        grid.children().add(viewport);
    }

    /// Releases the realized rows with their subscriptions, and unmounts what is outside the tree
    /// with the control: detached fixed rows, and fixed elements that were never scrolled into view.
    fn release_with_control(&self) {
        let state = self.list_state();
        self.add_unmount_hook(Box::new(move || {
            state.released.set(true);
            // The rows themselves are in the tree and were unmounted with it.
            drop(state.built.take());
            for item in state.parked.take() {
                for row in item.rows {
                    unmount_region_subtree(&(row as Rc<dyn UIElementExt>));
                }
            }
            for segment in state.segments.take().list {
                if let Some(items) = as_lazy_items(&segment.child) {
                    items.set_changed_handler(None);
                } else if segment.child.visual_parent().is_none() {
                    unmount_region_subtree(&segment.child);
                }
            }
        }));
    }
}

fn focus_is_within(node: &Rc<dyn UIElementExt>) -> bool {
    node.focus_state() != FocusState::Unfocused
        || node.visual_children().iter().any(focus_is_within)
}
