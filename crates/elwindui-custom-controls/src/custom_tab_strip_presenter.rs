use super::core::base::{Point, Rect, Size};
use super::core::layout::Visibility;
use super::core::theme::BrushStyle;
use super::core::ui::{LayoutExt, UIElementExt};
use super::{
    ChromeIcon, CloseButtonPresentation, CustomTabCloseButton, CustomTabCloseButtonExt,
    CustomTabViewItem, TabStripPosition, TabWidthMode,
};
use std::cell::{Cell, RefCell};

use std::rc::{Rc, Weak};

pub(crate) const TAB_STRIP_HEIGHT: f32 = 32.0;
const TAB_STRIP_FRAME_INSET: f32 = 0.0;
const TAB_HEADER_MAX_WIDTH: f32 = 200.0;
/// Natural-width ceiling of a generic compact header.
const GENERIC_COMPACT_MAX_WIDTH: f32 = 240.0;
/// Gap between the last tab header and the add button (Issue #334).
const ADD_BUTTON_GAP: f32 = 4.0;
/// Add-button slot width: the standard WinUI 3 TabView's 32×24 button, 24×24 in connected chrome.
const ADD_BUTTON_WIDTH: f32 = 32.0;
const CONNECTED_ADD_BUTTON_WIDTH: f32 = 24.0;

/// Width of each generic scroll button, the standard WinUI 3 TabView `ScrollDecreaseButton` /
/// `ScrollIncreaseButton` slot.
const SCROLL_BUTTON_WIDTH: f32 = 32.0;
/// How far one scroll-button click or wheel step moves the strip (WinUI TabView `c_scrollAmount`).
const SCROLL_STEP: f32 = 50.0;
/// Room the header viewport keeps on each side for the selected outline's feet, which extend
/// beyond a header's logical width.
const VIEWPORT_PAD: f32 = 4.0;

/// Horizontal scrolling of the generic strip (WinUI TabView's ScrollViewer). The connected
/// (Docking) strip never scrolls: like WinUI.Dock, its overflow is clipped by its owner.
#[derive(Default)]
struct TabStripScroll {
    offset: Cell<f32>,
    overflowing: Cell<bool>,
    content_width: Cell<f32>,
    /// The header widths of the last Arrange.
    header_widths: RefCell<Vec<f32>>,
    viewport_width: Cell<f32>,
    last_tabs_width: Cell<f32>,
    bring_selected_into_view: Cell<bool>,
}

/// Private clipping viewport between the strip and its headers. It owns the headers as Visual
/// children, so headers scrolled under the scroll buttons or the add button are clipped, as by
/// WinUI TabView's ScrollViewer. Its Measure and Arrange are the strip's header layout.
#[elwindui::component(inherits HorizontalLayout)]
pub(crate) struct TabStripViewport {
    #[state(default = None)]
    owner: Option<std::rc::Weak<CustomTabStripPresenter>>,
    body: view! {},
}

#[elwindui::component]
impl TabStripViewport {
    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let owner: Option<Rc<CustomTabStripPresenter>> = self.owner().and_then(|o| o.upgrade());
        owner.map_or_else(Size::default, |owner| owner.measure_headers(available))
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        let owner: Option<Rc<CustomTabStripPresenter>> = self.owner().and_then(|o| o.upgrade());
        if let Some(owner) = owner {
            owner.arrange_headers(final_size);
        }
        final_size
    }
}

impl TabStripViewport {
    /// Whether `presenter` owns this viewport.
    pub(crate) fn is_owned_by(&self, presenter: &CustomTabStripPresenter) -> bool {
        let owner: Option<Rc<CustomTabStripPresenter>> =
            self.owner().and_then(|owner| owner.upgrade());
        owner.is_some_and(|owner| std::ptr::eq(owner.as_ref(), presenter))
    }
}

/// One stretch of the strip's baseline rule, or its page joint. A component so its brush style
/// keeps resolving against the element's own environment.
#[elwindui::component(inherits Grid)]
struct TabStripRule {
    #[prop(default = BrushStyle::Separator)]
    line: BrushStyle,
    body: view! {
        rows: [super::core::layout::GridLength::Star(1.0)]
        columns: [super::core::layout::GridLength::Star(1.0)]
        hit_test_visible: false
        Rectangle {
            fill: line
            hit_test_visible: false
        }
    },
}

#[elwindui::component]
impl TabStripRule {}

/// Width of each of the selected outline's feet, up to the inner edge of its side line.
const FOOT_WIDTH: f32 = 5.0;

/// Minimum equal-mode width of a generic header: the native WinUI 3 TabView style's
/// `TabViewItemMinWidth` (the spec's 100–240 range).
const GENERIC_MIN_WIDTH: f32 = 100.0;

#[cfg(test)]
std::thread_local! {
    static ITEM_MEASURE_CALLS: Cell<usize> = const { Cell::new(0) };
}

/// Private presenter that owns the ordered tab-header controls and delegates layout to
/// `HorizontalLayout`.
#[elwindui::component(inherits HorizontalLayout)]
pub(crate) struct CustomTabStripPresenter {
    #[prop(default = Vec::new())]
    items: Vec<Rc<CustomTabViewItem>>,
    #[prop(default = 0)]
    selected_index: usize,
    #[prop(default = TabStripPosition::Top)]
    tab_strip_position: TabStripPosition,
    #[prop(default = TabWidthMode::Equal)]
    tab_width_mode: TabWidthMode,
    #[state(default = false)]
    connected_chrome: bool,
    #[prop(default = CloseButtonPresentation::Always)]
    close_button_presentation: CloseButtonPresentation,
    // Shows the add button after the last header. It is not a tab: it takes no index, selection
    // or drag, and reserves its width before the headers share the rest (Issue #334).
    #[prop(default = false)]
    show_add_button: bool,
    // Accessible name of the add button (the owning CustomTabView's `add_button_label`).
    #[prop(default = String::from("Add tab"))]
    add_button_label: String,
    // The strip's baseline rule: its colour and how far it starts before the first header.
    #[prop(default = BrushStyle::Separator)]
    baseline_fill: BrushStyle,
    #[prop(default = 0.0)]
    leading_rule_width: f32,
    // The page background the selected header opens onto (transparent in connected chrome).
    #[prop(default = BrushStyle::Value(super::core::graphics::Color::TRANSPARENT.into()))]
    page_fill: BrushStyle,
    // The CustomTabView the add button is exposed under: its logical parent, so accessibility
    // traversal treats it as public content of that control rather than private template chrome.
    #[state(default = None)]
    semantic_owner: Option<std::rc::Weak<dyn UIElementExt>>,
    #[state(default = None)]
    add_button: Option<Rc<CustomTabCloseButton>>,
    #[state(default = None)]
    add_callback: Option<Rc<dyn Fn()>>,
    #[state(default = Vec::new())]
    bound_items: Vec<std::rc::Weak<CustomTabViewItem>>,
    #[state(default = None)]
    viewport: Option<Rc<TabStripViewport>>,
    // The baseline rule before and after the selected header, whose outline continues it.
    #[state(default = None)]
    baseline_rules: Option<[Rc<TabStripRule>; 2]>,
    // Fills the seam between the selected header and the page.
    #[state(default = None)]
    page_joint: Option<Rc<TabStripRule>>,
    #[state(default = None)]
    scroll_backward_button: Option<Rc<CustomTabCloseButton>>,
    #[state(default = None)]
    scroll_forward_button: Option<Rc<CustomTabCloseButton>>,
    #[state(default = Rc::new(TabStripScroll::default()))]
    scroll: Rc<TabStripScroll>,
    #[state(default = None)]
    last_presented_selected_index: Option<usize>,
    #[state(default = None)]
    last_presented_tab_strip_position: Option<TabStripPosition>,
    #[state(default = None)]
    last_presented_compact_tabs: Option<TabWidthMode>,
    #[state(default = None)]
    last_presented_close_button_presentation: Option<CloseButtonPresentation>,
    body: view! {
        on_mount {
            this.reconcile_items();
        }
        on_update(items, selected_index, tab_strip_position, tab_width_mode, close_button_presentation, show_add_button, add_button_label, baseline_fill, page_fill, leading_rule_width) {
            this.sync_property_update();
            this.sync_add_button();
            this.sync_baseline_rules();
        }
    },
}

impl CustomTabStripPresenter {
    pub(crate) fn apply_connected_chrome(&self, connected: bool) {
        if self.connected_chrome() != connected {
            self.set_connected_chrome(connected);
            // The header constraints depend on the chrome.
            self.invalidate_header_layout();
            for (index, item) in self.items().iter().enumerate() {
                item.apply_connected_chrome(connected);
                item.set_title_collapsed(self.title_collapsed(index));
            }
            if let Some(button) = self.add_button() {
                button.set_connected_chrome(connected);
            }
            if self.show_add_button() {
                // The reserved add-button width depends on the chrome.
                self.invalidate_measure();
            }
        }
    }

    /// Sets the control the add button is exposed under (see `semantic_owner`).
    pub(crate) fn set_add_button_semantic_owner(&self, owner: std::rc::Weak<dyn UIElementExt>) {
        self.set_semantic_owner(Some(owner));
        if let Some(button) = self.add_button() {
            self.expose_add_button(&button);
        }
        self.expose_scroll_buttons();
    }

    /// Exposes the scroll buttons under the CustomTabView, as the add button is: their logical
    /// parent is the semantic owner, so accessibility traversal treats them as public content of
    /// that control rather than private template chrome (WinUI exposes the TabView's
    /// `ScrollDecreaseButton` / `ScrollIncreaseButton` to UI Automation).
    fn expose_scroll_buttons(&self) {
        let Some(owner) = self.semantic_owner() else {
            return;
        };
        for button in [self.scroll_backward_button(), self.scroll_forward_button()]
            .into_iter()
            .flatten()
        {
            let base = button.as_ui_element();
            let same_owner = base
                .parent
                .borrow()
                .as_ref()
                .is_some_and(|current| Weak::<dyn UIElementExt>::ptr_eq(current, &owner));
            if !same_owner {
                *base.parent.borrow_mut() = Some(owner.clone());
                button.request_accessibility_update();
            }
        }
    }

    /// Requests one add, as a pointer click or an accessibility Activate does.
    fn request_add(&self) {
        if let Some(callback) = self.add_callback() {
            callback();
        }
    }

    /// Accessibility of the add button: a Button named by `add_button_label` that advertises
    /// Activate, logically owned by the CustomTabView so it is not suppressed as template chrome.
    fn expose_add_button(&self, button: &Rc<CustomTabCloseButton>) {
        use super::core::accessibility::{
            AccessibilityActionKind, AccessibilityRole, AccessibilitySemantics,
        };
        let label = self.add_button_label();
        let current = button.intrinsic_accessibility_semantics();
        if current.as_ref().and_then(|s| s.label.as_deref()) != Some(label.as_str()) {
            let mut semantics = AccessibilitySemantics::new(AccessibilityRole::Button);
            semantics.label = Some(label);
            semantics.actions = vec![AccessibilityActionKind::Activate];
            button.set_intrinsic_accessibility_semantics(semantics);
        }
        let owner = self.semantic_owner();
        let base = button.as_ui_element();
        let current_parent: Option<Weak<dyn UIElementExt>> = base.parent.borrow().clone();
        let same_owner = match (current_parent.as_ref(), owner.as_ref()) {
            (Some(current), Some(owner)) => {
                let current: *const dyn UIElementExt = current.as_ptr();
                let owner: *const dyn UIElementExt = owner.as_ptr();
                std::ptr::addr_eq(current, owner)
            }
            (None, None) => true,
            _ => false,
        };
        if !same_owner {
            *base.parent.borrow_mut() = owner;
            button.request_accessibility_update();
        }
    }

    /// Makes the owning CustomTabView each header item's logical parent (Issue #359). The strip
    /// adds items as its visual children, which would otherwise leave their logical parent inside
    /// the private template, so accessibility traversal would treat every tab and its page as
    /// template chrome and expose none of them.
    fn adopt_items(&self, items: &[Rc<CustomTabViewItem>]) {
        let Some(owner) = self.semantic_owner() else {
            return;
        };
        for item in items {
            let base = item.as_ui_element();
            let same_owner = base
                .parent
                .borrow()
                .as_ref()
                .is_some_and(|current| Weak::<dyn UIElementExt>::ptr_eq(current, &owner));
            if !same_owner {
                *base.parent.borrow_mut() = Some(owner.clone());
                item.request_accessibility_update();
            }
        }
    }

    /// Re-evaluates the add button's palette and glyph on an explicit theme refresh (#347).
    pub(crate) fn refresh_theme(&self) {
        if let Some(button) = self.add_button() {
            button.refresh_palette();
        }
    }

    /// Installs, or with `None` removes, the add-button click callback.
    pub(crate) fn set_on_add(&self, callback: Option<Rc<dyn Fn()>>) {
        self.set_add_callback(callback);
    }

    /// The add button, while it is shown.
    pub(crate) fn shown_add_button(&self) -> Option<Rc<CustomTabCloseButton>> {
        self.show_add_button().then(|| self.add_button()).flatten()
    }

    /// Width the add button reserves before the headers share the strip, or zero when hidden.
    fn add_button_reserve(&self) -> f32 {
        if !self.show_add_button() {
            return 0.0;
        }
        ADD_BUTTON_GAP + self.add_button_width()
    }

    fn add_button_width(&self) -> f32 {
        if self.connected_chrome() {
            CONNECTED_ADD_BUTTON_WIDTH
        } else {
            ADD_BUTTON_WIDTH
        }
    }

    /// Keeps the add button as the last visual child exactly while it is shown. Created once and
    /// reused; a click forwards to the current callback, so it requests and never edits the list.
    fn sync_add_button(&self) {
        let button = match self.add_button() {
            Some(button) => button,
            None if self.show_add_button() => {
                let button = CustomTabCloseButton::new();
                button.set_glyph_kind(ChromeIcon::Add);
                button.set_glyph_visible(true);
                button.set_connected_chrome(self.connected_chrome());
                let weak_self = super::weak_self_from_visual_owner::<Self>(self);
                button.set_on_close(Some(Rc::new(move || {
                    let presenter: Option<Rc<CustomTabStripPresenter>> = weak_self.upgrade();
                    if let Some(presenter) = presenter {
                        presenter.request_add();
                    }
                })));
                let weak_self = super::weak_self_from_visual_owner::<Self>(self);
                button.set_on_accessibility_action(Box::new(move |action| {
                    if action == super::core::accessibility::AccessibilityAction::Activate {
                        let presenter: Option<Rc<CustomTabStripPresenter>> = weak_self.upgrade();
                        if let Some(presenter) = presenter {
                            presenter.request_add();
                        }
                    }
                }));
                self.set_add_button(Some(button.clone()));
                button
            }
            None => return,
        };
        self.expose_add_button(&button);
        let visual: Rc<dyn UIElementExt> = button;
        let children = LayoutExt::children(self);
        let current = children.to_vec();
        let at_end = current.last().is_some_and(|last| Rc::ptr_eq(last, &visual));
        let present = current.iter().any(|child| Rc::ptr_eq(child, &visual));
        if self.show_add_button() {
            if !at_end {
                if present {
                    children.remove(&visual);
                }
                children.add(visual);
            }
        } else if present {
            children.remove(&visual);
        }
        // Adding or removing the child already invalidates measure. Unchanged structure (a
        // selection-only update, an equal assignment) leaves the measured strip valid.
    }

    /// Whether headers keep their content width (`SizeToContent` or `Compact`) rather than an
    /// equal share.
    fn sizes_to_content_mode(&self) -> bool {
        self.tab_width_mode() != TabWidthMode::Equal
    }

    /// WinUI `Compact`: an unselected generic header shows only its icon. Docking's connected
    /// presentation keeps titles, as WinUI.Dock's TabViewItem template has no Compact state.
    fn title_collapsed(&self, index: usize) -> bool {
        self.tab_width_mode() == TabWidthMode::Compact
            && !self.connected_chrome()
            && index != self.selected_index()
    }

    /// Compact headers are measured against this ceiling and keep their content width up to it.
    fn compact_ceiling(&self) -> f32 {
        if self.connected_chrome() {
            TAB_HEADER_MAX_WIDTH
        } else {
            GENERIC_COMPACT_MAX_WIDTH
        }
    }

    /// The shared width of equal-mode headers in a tab area `tabs_width` wide. Connected headers
    /// take an equal share capped at 200. Generic headers follow the native TabView `Equal` mode:
    /// an equal share clamped to `TabViewItemMinWidth` /
    /// `TabViewItemMaxWidth` (100–240). Both round down to whole pixels, as the native TabView does,
    /// which keeps the header edges off fractional pixels.
    fn equal_width(&self, tabs_width: f32, count: usize) -> f32 {
        if count == 0 {
            return 0.0;
        }
        if self.connected_chrome() {
            let inner = if tabs_width.is_finite() {
                (tabs_width - TAB_STRIP_FRAME_INSET * 2.0).max(0.0)
            } else {
                TAB_HEADER_MAX_WIDTH * count as f32
            };
            (inner / count as f32).floor().min(TAB_HEADER_MAX_WIDTH)
        } else if tabs_width.is_finite() {
            (tabs_width / count as f32)
                .floor()
                .clamp(GENERIC_MIN_WIDTH, GENERIC_COMPACT_MAX_WIDTH)
        } else {
            GENERIC_COMPACT_MAX_WIDTH
        }
    }

    /// The width every visible header is measured with: the compact ceiling, or the equal width.
    fn header_constraint(&self, tabs_width: f32, count: usize) -> f32 {
        if self.sizes_to_content_mode() {
            self.compact_ceiling()
        } else {
            self.equal_width(tabs_width, count)
        }
    }

    /// The logical width of each header, from its DesiredSize: a compact header keeps its content
    /// width (WinUI TabView `Compact` / `SizeToContent`), an equal header the shared width, one
    /// with an explicit `width` that width. Headers are never reduced to fit; overflow is clipped
    /// (connected, like WinUI.Dock). A collapsed header (Docking hides a dragged tab) takes no
    /// width, so the others close up.
    fn header_widths(&self, items: &[Rc<CustomTabViewItem>], tabs_width: f32) -> Vec<f32> {
        let compact = self.sizes_to_content_mode();
        let ceiling = self.compact_ceiling();
        let equal = self.equal_width(tabs_width, visible_count(items));
        items
            .iter()
            .map(|item| {
                if item.visibility() != Visibility::Visible {
                    0.0
                } else if compact || item.explicit_width().is_some() {
                    item.measured_intrinsic_header_width(ceiling).unwrap_or(0.0)
                } else {
                    equal
                }
            })
            .collect()
    }

    /// Resolves a point against the retained arranged tab headers. This intentionally reads only
    /// the last layout result: a drag preview must not reconcile the presenter or measure pages.
    pub(crate) fn tab_insertion_index_at(&self, point: Point) -> Option<usize> {
        let width = self.arranged_width()?;
        let height = self.arranged_height()?;
        if !width.is_finite()
            || !height.is_finite()
            || width < 0.0
            || height < 0.0
            || !point.x.is_finite()
            || !point.y.is_finite()
            || point.x < 0.0
            || point.x > width
            || point.y < 0.0
            || point.y > height
        {
            return None;
        }
        let items = self.items();
        if visible_count(&items) == 0 {
            return Some(0);
        }
        for (index, item) in items.iter().enumerate() {
            // A collapsed header (the dragged tab's) has no place among the others.
            if item.visibility() != Visibility::Visible {
                continue;
            }
            let offset = self.header_strip_offset(item)?;
            let item_width = item.arranged_width()?;
            if !offset.x.is_finite() || !item_width.is_finite() || item_width < 0.0 {
                return None;
            }
            if point.x <= offset.x + item_width * 0.5 {
                return Some(index);
            }
        }
        Some(items.len())
    }

    /// Returns the retained header boundary for an insertion index. `width` is zero so the
    /// docking runtime can apply its single shared marker width without changing tab geometry.
    pub(crate) fn tab_insertion_boundary(&self, index: usize) -> Option<Rect> {
        let height = self.arranged_height()?;
        let items = self.items();
        if index > items.len() || !height.is_finite() || height < 0.0 {
            return None;
        }
        // A strip whose only tab is being dragged takes it back like an empty one.
        if visible_count(&items) == 0 {
            return (index == 0).then_some(Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height,
            });
        }
        // A collapsed header (the dragged tab's) has no edge, so the nearest visible one gives it.
        let visible = |item: &&Rc<CustomTabViewItem>| item.visibility() == Visibility::Visible;
        let (item, trailing) = match items[index..].iter().find(visible) {
            Some(item) => (item, false),
            None => (items[..index].iter().rev().find(visible)?, true),
        };
        let offset = self.header_strip_offset(item)?;
        let x = if trailing {
            offset.x + item.arranged_width()? - item.header_overhang()
        } else {
            offset.x + item.header_overhang()
        };
        let (y, item_height) = (offset.y, item.arranged_height()?);
        (x.is_finite() && y.is_finite() && item_height.is_finite() && item_height >= 0.0).then_some(
            Rect {
                x,
                y,
                width: 0.0,
                height: item_height,
            },
        )
    }

    fn sync_property_update(&self) {
        let items = self.items();
        let unchanged = self.bound_items().len() == items.len()
            && self
                .bound_items()
                .iter()
                .zip(items.iter())
                .all(|(old, new)| old.upgrade().is_some_and(|old| Rc::ptr_eq(&old, new)));
        if unchanged {
            let selected = self.selected_index();
            let position = self.tab_strip_position();
            let compact = self.tab_width_mode();
            let close = self.close_button_presentation();
            let selection_changed = self.last_presented_selected_index() != Some(selected);
            let presentation_changed = self.last_presented_tab_strip_position() != Some(position)
                || self.last_presented_compact_tabs() != Some(compact)
                || self.last_presented_close_button_presentation() != Some(close);
            if selection_changed && !presentation_changed {
                self.sync_selection_only(&items, self.last_presented_selected_index(), selected);
            } else if presentation_changed {
                self.sync_items(&items);
                // The strip and its viewport's header Measure read these properties directly.
                self.invalidate_header_layout();
            }
        } else {
            self.reconcile_items();
        }
    }

    pub(crate) fn reconcile_items(&self) {
        let items = self.items();
        let unchanged = self.bound_items().len() == items.len()
            && self
                .bound_items()
                .iter()
                .zip(items.iter())
                .all(|(old, new)| old.upgrade().is_some_and(|old| Rc::ptr_eq(&old, new)));
        self.ensure_strip_chrome();
        if !unchanged {
            let viewport = self.viewport().expect("strip chrome exists");
            let children = LayoutExt::children(viewport.as_ref());
            children.clear();
            for item in &items {
                let visual: Rc<dyn UIElementExt> = item.clone();
                children.add(visual);
            }
            self.set_bound_items(items.iter().map(Rc::downgrade).collect());
            self.scroll().bring_selected_into_view.set(true);
        }
        self.adopt_items(&items);
        self.sync_add_button();
        self.sync_items(&items);
    }

    fn sync_items(&self, items: &[Rc<CustomTabViewItem>]) {
        let selected = self.selected_index();
        let position = self.tab_strip_position();
        let compact = self.tab_width_mode();
        let presentation = self.close_button_presentation();
        for (index, item) in items.iter().enumerate() {
            item.apply_connected_chrome(self.connected_chrome());
            item.set_presentation(
                index == selected,
                item.pointer_over(),
                position,
                presentation,
            );
            item.set_title_collapsed(self.title_collapsed(index));
        }
        self.fit_outline_to_last_layout(items, selected);
        self.set_last_presented_selected_index(Some(selected));
        self.set_last_presented_tab_strip_position(Some(position));
        self.set_last_presented_compact_tabs(Some(compact));
        self.set_last_presented_close_button_presentation(Some(presentation));
    }

    fn sync_selection_only(
        &self,
        items: &[Rc<CustomTabViewItem>],
        previous: Option<usize>,
        selected: usize,
    ) {
        for index in [previous, Some(selected)].into_iter().flatten() {
            if let Some(item) = items.get(index) {
                item.set_presentation(
                    index == selected,
                    item.pointer_over(),
                    self.tab_strip_position(),
                    self.close_button_presentation(),
                );
                // WinUI `Compact`: the selected header shows its title, the others their icon.
                item.set_title_collapsed(self.title_collapsed(index));
            }
        }
        self.fit_outline_to_last_layout(items, selected);
        self.set_last_presented_selected_index(Some(selected));
        self.set_last_presented_compact_tabs(Some(self.tab_width_mode()));
        // WinUI TabView brings the newly selected tab fully into view.
        if self.scroll().overflowing.get() {
            self.scroll().bring_selected_into_view.set(true);
        }
        // The baseline rule opens at the new selection.
        self.invalidate_arrange();
    }

    /// Fits a newly selected header's outline to the width it already has. A selection that changes
    /// no header's size keeps the viewport's Measure, which fits the outline otherwise.
    fn fit_outline_to_last_layout(&self, items: &[Rc<CustomTabViewItem>], selected: usize) {
        let Some(item) = items.get(selected) else {
            return;
        };
        if item.measured_size().is_none() {
            // Its width is not known yet, and the coming Measure may return the old size.
            if let Some(viewport) = self.viewport() {
                viewport.invalidate_measure();
            }
            return;
        }
        let widths = self.header_widths(items, self.scroll().last_tabs_width.get());
        if let Some(width) = widths.get(selected)
            && *width > 0.0
        {
            item.fit_outline(width + 2.0 * item.header_overhang());
        }
    }

    /// Invalidates the strip and the viewport that measures the headers. The viewport reads the
    /// width mode and chrome from the strip, so a change to them must reach its Measure too, or
    /// the viewport would reuse its result for the same constraint.
    fn invalidate_header_layout(&self) {
        if let Some(viewport) = self.viewport() {
            viewport.invalidate_measure();
        }
        self.invalidate_measure();
    }

    /// Creates the header viewport and the two scroll buttons once, as the first Visual children.
    fn ensure_strip_chrome(&self) {
        if self.viewport().is_some() {
            return;
        }
        let weak_self = super::weak_self_from_visual_owner::<Self>(self);
        // The leading rule and the first header's foot start before the strip. The viewport clips
        // scrolled headers and the owning CustomTabView everything else.
        self.set_clip_to_bounds(Some(false));
        let rules = [TabStripRule::new(), TabStripRule::new()];
        let joint = TabStripRule::new();
        let viewport = TabStripViewport::new();
        viewport.set_clip_to_bounds(Some(true));
        viewport.set_owner(Some(weak_self.clone()));
        let backward = Self::scroll_button(
            &weak_self,
            ChromeIcon::ScrollBackward,
            -SCROLL_STEP,
            "Scroll tab list backward",
        );
        let forward = Self::scroll_button(
            &weak_self,
            ChromeIcon::ScrollForward,
            SCROLL_STEP,
            "Scroll tab list forward",
        );
        let children = LayoutExt::children(self);
        let existing = children.to_vec();
        children.clear();
        for chrome in [
            rules[0].clone() as Rc<dyn UIElementExt>,
            rules[1].clone(),
            joint.clone(),
            viewport.clone(),
            backward.clone(),
            forward.clone(),
        ] {
            children.add(chrome);
        }
        for child in existing {
            children.add(child);
        }
        self.set_baseline_rules(Some(rules));
        self.set_page_joint(Some(joint));
        self.sync_baseline_rules();
        self.set_viewport(Some(viewport));
        self.set_scroll_backward_button(Some(backward));
        self.set_scroll_forward_button(Some(forward));
        self.expose_scroll_buttons();
        self.register_routed_handler::<super::core::input::PointerWheelEventArgs>(
            "on_pointer_wheel_changed",
            Box::new(move |event, args| {
                let presenter: Option<Rc<CustomTabStripPresenter>> = weak_self.upgrade();
                let Some(presenter) = presenter else {
                    return;
                };
                if args.handled.get() || !presenter.scroll().overflowing.get() {
                    return;
                }
                // Platform wheel units differ, so each wheel event moves one scroll step.
                let direction = if event.delta_x != 0.0 {
                    event.delta_x.signum()
                } else {
                    -event.delta_y.signum()
                };
                if direction != 0.0 {
                    presenter.scroll_by(direction * SCROLL_STEP);
                    args.handled.set(true);
                }
            }),
        );
    }

    fn sync_baseline_rules(&self) {
        for rule in self.baseline_rules().iter().flatten() {
            rule.set_line(self.baseline_fill());
        }
        if let Some(joint) = self.page_joint() {
            joint.set_line(self.page_fill());
        }
        self.invalidate_arrange();
    }

    /// Lays the baseline rule on both sides of the selected header's `span`, or all along the strip
    /// when no selected header is in view. The two never overlap the outline: the lines are
    /// translucent, so an overlap would show as a darker or doubled line.
    fn arrange_baseline_rules(&self, span: Option<(f32, f32)>, final_size: Size) {
        let Some([before, after]) = self.baseline_rules() else {
            return;
        };
        let start = -self.leading_rule_width();
        let end = final_size.width.max(start);
        let (open, close) = span.map_or((end, end), |(open, close)| {
            (open.clamp(start, end), close.clamp(start, end))
        });
        let y = if self.tab_strip_position() == TabStripPosition::Top {
            final_size.height - 1.0
        } else {
            0.0
        };
        for (rule, from, to) in [(before, start, open), (after, close, end)] {
            rule.arrange(Rect {
                x: from,
                y,
                width: to - from,
                height: 1.0,
            });
        }
    }

    /// Lays the page background across the boundary between the selected header and the page.
    /// Without it both fills end on that boundary, and between two pixels their antialiased edges
    /// let the backdrop through as a thin line. `span` is the visible part between the outline's
    /// feet: their line is translucent and would look lighter over the joint. The page is drawn
    /// over the joint.
    fn arrange_page_joint(&self, span: Option<(f32, f32)>, height: f32) {
        let Some(joint) = self.page_joint() else {
            return;
        };
        let (left, right) = span.unwrap_or_default();
        let boundary = if self.tab_strip_position() == TabStripPosition::Top {
            height
        } else {
            0.0
        };
        joint.arrange(Rect {
            x: left,
            y: boundary - 1.0,
            width: (right - left).max(0.0),
            height: 2.0,
        });
    }

    /// Room kept after the last generic header for its outline's foot. The add button's gap
    /// already leaves it, and connected feet stay inside their header.
    fn trailing_foot_reserve(&self) -> f32 {
        if self.connected_chrome() || self.show_add_button() {
            0.0
        } else {
            crate::custom_tab_view_item::GENERIC_HEADER_OVERHANG
        }
    }

    fn scroll_button(
        weak_self: &Weak<Self>,
        icon: ChromeIcon,
        delta: f32,
        label: &str,
    ) -> Rc<CustomTabCloseButton> {
        use super::core::accessibility::{
            AccessibilityAction, AccessibilityActionKind, AccessibilityRole, AccessibilitySemantics,
        };
        let button = CustomTabCloseButton::new();
        button.set_glyph_kind(icon);
        button.set_glyph_visible(true);
        button.set_visibility(Visibility::Collapsed);
        let weak = weak_self.clone();
        button.set_on_close(Some(Rc::new(move || {
            let presenter: Option<Rc<CustomTabStripPresenter>> = weak.upgrade();
            if let Some(presenter) = presenter {
                presenter.scroll_by(delta);
            }
        })));
        let weak = weak_self.clone();
        button.set_on_accessibility_action(Box::new(move |action| {
            if action == AccessibilityAction::Activate {
                let presenter: Option<Rc<CustomTabStripPresenter>> = weak.upgrade();
                if let Some(presenter) = presenter
                    && presenter.scroll_button_enabled(delta)
                {
                    presenter.scroll_by(delta);
                }
            }
        }));
        let mut semantics = AccessibilitySemantics::new(AccessibilityRole::Button);
        semantics.label = Some(label.to_owned());
        semantics.actions = vec![AccessibilityActionKind::Activate];
        button.set_intrinsic_accessibility_semantics(semantics);
        button
    }

    /// Whether the scroll button for `delta`'s direction is enabled.
    fn scroll_button_enabled(&self, delta: f32) -> bool {
        let button = if delta < 0.0 {
            self.scroll_backward_button()
        } else {
            self.scroll_forward_button()
        };
        button.is_some_and(|button| button.is_action_enabled())
    }

    /// Moves the generic strip's scroll offset by `delta`, within `[0, scrollable width]`. A
    /// scroll is arrange-only: the headers keep their measurements.
    pub(crate) fn scroll_by(&self, delta: f32) {
        let scroll = self.scroll();
        if !scroll.overflowing.get() {
            return;
        }
        let max_offset = (scroll.content_width.get() - scroll.viewport_width.get()).max(0.0);
        let next = (scroll.offset.get() + delta).clamp(0.0, max_offset);
        if next != scroll.offset.get() {
            scroll.offset.set(next);
            if let Some(viewport) = self.viewport() {
                viewport.invalidate_arrange();
            }
            self.invalidate_arrange();
        }
    }

    /// The current horizontal scroll offset of the generic strip.
    #[cfg(test)]
    pub(crate) fn scroll_offset(&self) -> f32 {
        self.scroll().offset.get()
    }

    /// The style laid across the boundary between the selected header and the page.
    #[cfg(test)]
    pub(crate) fn joint_fill_for_test(&self) -> BrushStyle {
        self.page_joint().expect("a laid out strip").line()
    }

    /// Whether the generic strip currently overflows and shows its scroll buttons.
    #[cfg(test)]
    pub(crate) fn is_overflowing(&self) -> bool {
        self.scroll().overflowing.get()
    }

    /// The scroll buttons, backward then forward.
    pub(crate) fn scroll_buttons(
        &self,
    ) -> Option<(Rc<CustomTabCloseButton>, Rc<CustomTabCloseButton>)> {
        Some((
            self.scroll_backward_button()?,
            self.scroll_forward_button()?,
        ))
    }

    /// The strip-relative offset of a header: the viewport's offset plus the header's own.
    fn header_strip_offset(&self, item: &CustomTabViewItem) -> Option<Point> {
        let local = item.arranged_offset()?;
        let viewport = self
            .viewport()
            .and_then(|viewport| viewport.arranged_offset())
            .unwrap_or(Point { x: 0.0, y: 0.0 });
        Some(Point {
            x: viewport.x + local.x,
            y: viewport.y + local.y,
        })
    }

    /// The viewport's Measure: each visible header once, with the constraint it is arranged in
    /// (WinUI measures a child with the constraint it arranges it in). `available.width` is the
    /// strip's tab area. Returns the content size.
    fn measure_headers(&self, available: Size) -> Size {
        let size = self.measure_header_items(available);
        // Headers may change while their sum, and so every size the layout compares, stays the
        // same: the strip still places its scroll position and its baseline by each of them.
        let widths = self.header_widths(&self.items(), self.scroll().last_tabs_width.get());
        if *self.scroll().header_widths.borrow() != widths {
            super::core::ui::update_during_layout(|| self.invalidate_arrange());
        }
        size
    }

    fn measure_header_items(&self, available: Size) -> Size {
        let items = self.items();
        let constraint = self.header_constraint(available.width, visible_count(&items));
        let header_size = |item: &CustomTabViewItem| Size {
            width: constraint + 2.0 * item.header_overhang(),
            height: available.height,
        };
        for item in &items {
            if item.visibility() != Visibility::Visible {
                // Measures to zero, so the size it returns with reaches this viewport as a change.
                item.measure(header_size(item));
                continue;
            }
            #[cfg(test)]
            ITEM_MEASURE_CALLS.with(|calls| calls.set(calls.get() + 1));
            item.measure(header_size(item));
        }
        let widths = self.header_widths(&items, self.scroll().last_tabs_width.get());
        for (item, width) in items.iter().zip(&widths) {
            if *width > 0.0 {
                let outline = width + 2.0 * item.header_overhang();
                super::core::ui::update_during_layout(|| item.fit_outline(outline));
                // Settles the outline here; it has no size, so the header's stays.
                item.measure(header_size(item));
            }
        }
        Size {
            width: widths.iter().sum::<f32>() + 2.0 * VIEWPORT_PAD,
            height: TAB_STRIP_HEIGHT,
        }
    }

    /// The viewport's Arrange: headers left to right at their measured widths, shifted by the
    /// scroll offset. Arrange never measures and never reduces a header.
    fn arrange_headers(&self, final_size: Size) {
        let items = self.items();
        let mut x = VIEWPORT_PAD - self.scroll().offset.get();
        for (item, width) in items
            .iter()
            .zip(self.header_widths(&items, self.scroll().last_tabs_width.get()))
        {
            let overhang = item.header_overhang();
            item.arrange(Rect {
                x: x - overhang,
                y: 0.0,
                width: width + 2.0 * overhang,
                height: final_size.height,
            });
            x += width;
        }
    }

    /// Shows the scroll buttons exactly while the generic strip overflows.
    fn show_scroll_buttons(&self, shown: bool) {
        let visibility = if shown {
            Visibility::Visible
        } else {
            Visibility::Collapsed
        };
        for button in [self.scroll_backward_button(), self.scroll_forward_button()]
            .into_iter()
            .flatten()
        {
            if button.visibility() != visibility {
                button.set_visibility(visibility);
            }
        }
    }
}

#[elwindui::component]
impl CustomTabStripPresenter {
    /// Measures the header viewport with the tab area, then decides overflow: a generic strip
    /// whose headers are wider than the tab area scrolls and shows its scroll buttons (WinUI
    /// TabView); a connected strip reports its full content and its owner clips it (WinUI.Dock).
    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let items = self.items();
        let reserve = self.add_button_reserve();
        if let Some(button) = self.shown_add_button() {
            button.measure(Size {
                width: self.add_button_width(),
                height: available.height,
            });
        }
        self.ensure_strip_chrome();
        let tabs_width = (available.width - reserve - self.trailing_foot_reserve()).max(0.0);
        for rule in self
            .baseline_rules()
            .iter()
            .flatten()
            .chain(self.page_joint().iter())
        {
            rule.measure(Size {
                width: available.width,
                height: 1.0,
            });
        }
        let scroll = self.scroll();
        if scroll.last_tabs_width.get() != tabs_width {
            scroll.last_tabs_width.set(tabs_width);
            scroll.bring_selected_into_view.set(true);
        }
        let content_width: f32 = if let Some(viewport) = self.viewport() {
            viewport.measure(Size {
                width: tabs_width,
                height: available.height,
            });
            viewport
                .measured_size()
                .map_or(0.0, |size| size.width - 2.0 * VIEWPORT_PAD)
        } else {
            0.0
        };
        let overflowing = !items.is_empty()
            && !self.connected_chrome()
            && tabs_width.is_finite()
            && content_width > tabs_width + 0.5;
        // Arrange decides overflow from the width it actually allocates; Measure only measures
        // the buttons and reports the size it would like.
        if let Some((backward, forward)) = self.scroll_buttons() {
            for button in [backward, forward] {
                button.measure(Size {
                    width: SCROLL_BUTTON_WIDTH,
                    height: available.height,
                });
            }
        }
        let tabs_extent = if overflowing {
            tabs_width
        } else {
            content_width
        };
        Size {
            width: tabs_extent
                + TAB_STRIP_FRAME_INSET * 2.0
                + reserve
                + self.trailing_foot_reserve(),
            height: TAB_STRIP_HEIGHT,
        }
    }

    /// Arranges the viewport (between the scroll buttons while overflowing), clamps the scroll
    /// offset, brings the selected tab into view when asked, and places the add button after the
    /// visible tab area.
    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        let items = self.items();
        let reserve = self.add_button_reserve();
        let tabs_width = (final_size.width - reserve).max(0.0);
        let scroll = self.scroll();
        let widths = self.header_widths(&items, scroll.last_tabs_width.get());
        let content_width: f32 = widths.iter().sum();
        let selected = self.selected_index();
        // Overflow follows the width actually allocated, which can differ from the measured one
        // (WinUI updates its buttons from the presenter's arranged size). The connected strip
        // never scrolls.
        let overflowing = !items.is_empty()
            && !self.connected_chrome()
            && tabs_width.is_finite()
            && content_width > tabs_width - self.trailing_foot_reserve() + 0.5;
        scroll.overflowing.set(overflowing);
        self.show_scroll_buttons(overflowing);
        let (viewport_x, viewport_width) = if overflowing {
            (
                TAB_STRIP_FRAME_INSET + SCROLL_BUTTON_WIDTH,
                (tabs_width - TAB_STRIP_FRAME_INSET * 2.0 - 2.0 * SCROLL_BUTTON_WIDTH).max(0.0),
            )
        } else {
            (TAB_STRIP_FRAME_INSET, content_width)
        };
        // WinUI `OnItemsPresenterSizeChanged` brings the selected tab into view. Headers may
        // change without changing their sum, so each one's width counts.
        if scroll.viewport_width.get() != viewport_width || *scroll.header_widths.borrow() != widths
        {
            scroll.bring_selected_into_view.set(true);
        }
        scroll.viewport_width.set(viewport_width);
        scroll.content_width.set(content_width);
        scroll.header_widths.replace(widths.clone());
        let previous_offset = scroll.offset.get();
        let mut offset = if overflowing { previous_offset } else { 0.0 };
        if overflowing
            && scroll.bring_selected_into_view.get()
            && let Some(&width) = widths.get(selected)
            // A collapsed header has nothing to show.
            && width > 0.0
        {
            let start: f32 = widths[..selected].iter().sum();
            // A header wider than the viewport shows its start.
            if start < offset || width > viewport_width {
                offset = start;
            } else if start + width > offset + viewport_width {
                offset = start + width - viewport_width;
            }
        }
        scroll.bring_selected_into_view.set(false);
        offset = offset.clamp(0.0, (content_width - viewport_width).max(0.0));
        scroll.offset.set(offset);
        if let Some(viewport) = self.viewport() {
            if offset != previous_offset {
                // Arranged right below; a moved header is drawn without being recorded again.
                super::core::ui::update_during_layout(|| viewport.invalidate_arrange());
            }
            viewport.arrange(Rect {
                x: viewport_x - VIEWPORT_PAD,
                y: 0.0,
                width: viewport_width + 2.0 * VIEWPORT_PAD,
                height: final_size.height,
            });
        }
        if overflowing && let Some((backward, forward)) = self.scroll_buttons() {
            backward.arrange(Rect {
                x: TAB_STRIP_FRAME_INSET,
                y: 0.0,
                width: SCROLL_BUTTON_WIDTH,
                height: final_size.height,
            });
            forward.arrange(Rect {
                x: viewport_x + viewport_width,
                y: 0.0,
                width: SCROLL_BUTTON_WIDTH,
                height: final_size.height,
            });
            // WinUI TabView disables the decrease button at the start and the increase button
            // at the end (0.1 threshold).
            let max_offset = (content_width - viewport_width).max(0.0);
            backward.set_action_enabled_state(offset >= 0.1);
            forward.set_action_enabled_state((max_offset - offset).abs() >= 0.1);
        }
        let header = widths
            .get(selected)
            .filter(|width| **width > 0.0)
            .map(|width| {
                let overhang = items[selected].header_overhang();
                let start = viewport_x - offset + widths[..selected].iter().sum::<f32>();
                (start - overhang, start + width + overhang)
            })
            // Without an outline to meet, the rule stays closed.
            .filter(|(open, close)| super::support::selected_tab_has_contour(close - open));
        // Only the part of the header the viewport shows opens the rule.
        let span = if overflowing {
            let (first, last) = (
                viewport_x - VIEWPORT_PAD,
                viewport_x + viewport_width + VIEWPORT_PAD,
            );
            header
                .map(|(open, close)| (open.max(first), close.min(last)))
                .filter(|(open, close)| open < close)
        } else {
            header
        };
        self.arrange_baseline_rules(span, final_size);
        // The joint leaves out the outline's own feet, then what the viewport hides.
        let joint = header.zip(span).map(|((open, close), (first, last))| {
            (
                (open + FOOT_WIDTH).max(first),
                (close - FOOT_WIDTH).min(last),
            )
        });
        self.arrange_page_joint(joint, final_size.height);
        let tabs_end = if overflowing {
            viewport_x + viewport_width + SCROLL_BUTTON_WIDTH
        } else {
            TAB_STRIP_FRAME_INSET + content_width
        };
        self.arrange_add_button(tabs_end, final_size.height);
        final_size
    }
}

impl CustomTabStripPresenter {
    /// Places the shown add button `ADD_BUTTON_GAP` after `tabs_end`, the last header's edge.
    fn arrange_add_button(&self, tabs_end: f32, height: f32) {
        if let Some(button) = self.shown_add_button() {
            button.arrange(Rect {
                x: tabs_end + ADD_BUTTON_GAP,
                y: 0.0,
                width: self.add_button_width(),
                height,
            });
        }
    }
}

fn visible_count(items: &[Rc<CustomTabViewItem>]) -> usize {
    items
        .iter()
        .filter(|item| item.visibility() == Visibility::Visible)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ui::UIElementExt;

    #[test]
    fn equal_headers_share_the_strip_within_each_chromes_bounds() {
        let presenter = CustomTabStripPresenter::new();
        // Generic: native TabView `Equal`, whole pixels clamped to 100–240.
        assert_eq!(presenter.equal_width(452.0, 3), 150.0);
        assert_eq!(presenter.equal_width(150.0, 3), GENERIC_MIN_WIDTH);
        assert_eq!(presenter.equal_width(2000.0, 2), GENERIC_COMPACT_MAX_WIDTH);
        // Connected: an equal share capped at 200.
        presenter.apply_connected_chrome(true);
        assert_eq!(presenter.equal_width(200.0, 2), 100.0);
        assert_eq!(presenter.equal_width(640.0, 2), 200.0);
        assert_eq!(presenter.compact_ceiling(), 200.0);
    }

    #[test]
    fn overflowing_compact_headers_keep_their_content_width() {
        // WinUI.Dock: a compact header keeps its content width and the strip overflows (its
        // owner clips it); nothing is reduced to fit.
        let _probe = TextMeasureProbe::install();
        let (presenter, items) =
            connected_compact_strip(&["Solution Explorer", "A substantially longer header"]);
        presenter.measure(strip(160.0));
        arrange_strip(&presenter, 160.0);
        let mut x = 0.0;
        for item in &items {
            let natural = item.measured_intrinsic_header_width(200.0).unwrap();
            assert_eq!(item.arranged_width(), Some(natural));
            assert_eq!(strip_x(&presenter, item) + item.header_overhang(), x);
            x += natural;
        }
        assert!(x > 160.0, "the headers overflow the strip: {x}");
    }

    #[test]
    fn a_title_change_matches_a_fresh_strip_at_any_width() {
        let _probe = TextMeasureProbe::install();
        let titles = ["Solution Explorer", "Git Changes"];
        let grown = "Git Changes with a much longer title";
        let (presenter, items) = connected_compact_strip(&titles);
        presenter.measure(strip(160.0));
        arrange_strip(&presenter, 160.0);
        items[1].set_header(grown.to_owned());

        let (fresh, fresh_items) = connected_compact_strip(&[titles[0], grown]);
        for width in [160.0, 900.0, 60.0] {
            presenter.measure(strip(width));
            arrange_strip(&presenter, width);
            fresh.measure(strip(width));
            arrange_strip(&fresh, width);
            let geometry = |items: &[Rc<CustomTabViewItem>]| -> Vec<_> {
                items
                    .iter()
                    .map(|item| (item.arranged_offset(), item.arranged_width()))
                    .collect()
            };
            assert_eq!(
                geometry(&items),
                geometry(&fresh_items),
                "strip width {width}"
            );
        }
    }

    /// Issue #334 review: with the add button shown, a selection-only update or an equal
    /// re-sync leaves the measured strip valid; only a real show/hide changes it.
    #[test]
    fn unchanged_add_button_does_not_invalidate_the_strip_measure() {
        let presenter = CustomTabStripPresenter::new();
        let items = vec![CustomTabViewItem::new_item(), CustomTabViewItem::new_item()];
        presenter.set_items(items);
        presenter.reconcile_items();
        presenter.set_show_add_button(true);
        presenter.sync_add_button();
        let available = Size {
            width: 640.0,
            height: TAB_STRIP_HEIGHT,
        };
        presenter.measure(available);
        assert!(presenter.measured_size().is_some());

        presenter.sync_add_button();
        presenter.set_show_add_button(true);
        assert!(
            presenter.measured_size().is_some(),
            "an unchanged add button keeps the measured strip"
        );
        presenter.set_selected_index(1);
        presenter.sync_property_update();
        presenter.sync_add_button();
        assert!(
            presenter.measured_size().is_some(),
            "a selection-only update keeps the measured strip"
        );

        presenter.set_show_add_button(false);
        presenter.sync_add_button();
        assert!(
            presenter.measured_size().is_none(),
            "hiding the add button invalidates the strip"
        );
    }

    #[test]
    fn layout_does_not_mutate_tab_width_constraints() {
        let presenter = CustomTabStripPresenter::new();
        let item = CustomTabViewItem::new_item();
        presenter.set_items(vec![item.clone()]);
        presenter.reconcile_items();
        ITEM_MEASURE_CALLS.with(|calls| calls.set(0));

        presenter.measure(Size {
            width: 640.0,
            height: TAB_STRIP_HEIGHT,
        });
        assert_eq!(item.min_width(), None);
        assert_eq!(item.max_width(), None);

        presenter.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: TAB_STRIP_HEIGHT,
        });

        assert_eq!(item.min_width(), None);
        assert_eq!(item.max_width(), None);
        // Arrange without a new Measure keeps the measured 240 px header (WinUI arranges what
        // Measure produced). Generic headers extend by the outline overhang on both sides.
        assert_eq!(
            item.arranged_width(),
            Some(
                GENERIC_COMPACT_MAX_WIDTH
                    + 2.0 * crate::custom_tab_view_item::GENERIC_HEADER_OVERHANG
            )
        );
        presenter.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: TAB_STRIP_HEIGHT,
        });
        // Arrange at a width other than the measured one allocates without measuring again.
        assert_eq!(ITEM_MEASURE_CALLS.with(Cell::get), 1);
    }

    #[test]
    fn generic_equal_headers_use_whole_pixel_widths_and_overhang_both_edges() {
        let presenter = CustomTabStripPresenter::new();
        let items: Vec<_> = (0..3).map(|_| CustomTabViewItem::new_item()).collect();
        presenter.set_items(items.clone());
        presenter.reconcile_items();
        let size = Size {
            width: 456.0,
            height: TAB_STRIP_HEIGHT,
        };
        presenter.measure(size);
        presenter.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        });
        let overhang = crate::custom_tab_view_item::GENERIC_HEADER_OVERHANG;
        for (index, item) in items.iter().enumerate() {
            // (456 - 4) / 3 rounds down to the native 150 px: the last header's foot has its room
            // inside the strip, and edges stay on whole pixels.
            assert_eq!(strip_x(&presenter, item), index as f32 * 150.0 - overhang);
            assert_eq!(item.arranged_width(), Some(150.0 + 2.0 * overhang));
        }
        assert_eq!(presenter.tab_insertion_boundary(1).unwrap().x, 150.0);
        assert_eq!(presenter.tab_insertion_boundary(3).unwrap().x, 450.0);
    }

    #[test]
    fn arrange_reuses_tab_measurements_when_constraints_match() {
        let presenter = CustomTabStripPresenter::new();
        let item = CustomTabViewItem::new_item();
        presenter.set_items(vec![item]);
        presenter.set_tab_width_mode(TabWidthMode::SizeToContent);
        presenter.reconcile_items();
        ITEM_MEASURE_CALLS.with(|calls| calls.set(0));

        presenter.measure(Size {
            width: 200.0,
            height: TAB_STRIP_HEIGHT,
        });
        assert_eq!(ITEM_MEASURE_CALLS.with(Cell::get), 1);

        presenter.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: TAB_STRIP_HEIGHT,
        });

        presenter.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: TAB_STRIP_HEIGHT,
        });

        assert_eq!(ITEM_MEASURE_CALLS.with(Cell::get), 1);
    }

    struct CountingTextBackend(Rc<Cell<usize>>);

    impl crate::core::graphics::TextBackend for CountingTextBackend {
        fn default_text_style(&self) -> crate::core::graphics::ComputedTextStyle {
            crate::core::graphics::ComputedTextStyle::fallback()
        }

        fn measure_text(
            &self,
            request: &crate::core::graphics::TextMeasureRequest<'_>,
        ) -> crate::core::graphics::TextMeasureResult {
            self.0.set(self.0.get() + 1);
            crate::core::graphics::TextMeasureResult {
                size: Size {
                    width: (request.text.chars().count() as f32 * 7.0)
                        .min(request.available.width.max(0.0)),
                    height: 16.0,
                },
                baseline: 12.0,
                line_count: 1,
            }
        }
    }

    /// Installs a counting text backend for the test's thread and removes it on drop.
    struct TextMeasureProbe(Rc<Cell<usize>>);

    impl TextMeasureProbe {
        fn install() -> Self {
            let calls = Rc::new(Cell::new(0));
            crate::core::graphics::set_text_backend(Rc::new(CountingTextBackend(calls.clone())));
            Self(calls)
        }

        fn calls(&self) -> usize {
            self.0.get()
        }
    }

    impl Drop for TextMeasureProbe {
        fn drop(&mut self) {
            crate::core::graphics::clear_text_backend();
        }
    }

    fn reset_counters() {
        ITEM_MEASURE_CALLS.with(|calls| calls.set(0));
    }

    /// How many header Measure calls the strip's own Measure made since `reset_counters`.
    fn measure_calls() -> usize {
        ITEM_MEASURE_CALLS.with(Cell::get)
    }

    /// A header's x in strip coordinates (headers live in the strip's clipping viewport).
    fn strip_x(presenter: &CustomTabStripPresenter, item: &CustomTabViewItem) -> f32 {
        presenter.header_strip_offset(item).unwrap().x
    }

    fn strip(width: f32) -> Size {
        Size {
            width,
            height: TAB_STRIP_HEIGHT,
        }
    }

    fn arrange_strip(presenter: &CustomTabStripPresenter, width: f32) {
        presenter.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width,
            height: TAB_STRIP_HEIGHT,
        });
    }

    /// A connected compact strip like a Docking group with `compact_tabs`.
    fn connected_compact_strip(
        headers: &[&str],
    ) -> (Rc<CustomTabStripPresenter>, Vec<Rc<CustomTabViewItem>>) {
        let presenter = CustomTabStripPresenter::new();
        let items: Vec<_> = headers
            .iter()
            .map(|header| {
                let item = CustomTabViewItem::new_item();
                item.set_header((*header).to_owned());
                item
            })
            .collect();
        presenter.set_items(items.clone());
        presenter.set_tab_width_mode(TabWidthMode::SizeToContent);
        presenter.reconcile_items();
        presenter.apply_connected_chrome(true);
        (presenter, items)
    }

    #[test]
    fn intrinsic_width_reader_uses_the_retained_measurement_only() {
        let probe = TextMeasureProbe::install();
        let (presenter, items) = connected_compact_strip(&["Document"]);
        let item = &items[0];
        assert_eq!(item.measured_intrinsic_header_width(200.0), None);
        presenter.measure(strip(640.0));
        let text_calls = probe.calls();
        reset_counters();

        let width = item
            .measured_intrinsic_header_width(200.0)
            .expect("a measured header has a retained natural width");
        assert_eq!(item.measured_intrinsic_header_width(200.0), Some(width));
        assert!(width > "Document".len() as f32 * 7.0);
        assert_eq!(probe.calls(), text_calls);
        assert_eq!(measure_calls(), 0);
        assert_eq!(item.measured_intrinsic_header_width(40.0), Some(40.0));
    }

    #[test]
    fn presenter_arrange_never_measures() {
        let probe = TextMeasureProbe::install();
        let (presenter, items) = connected_compact_strip(&["One", "A longer title", "Three"]);
        presenter.measure(strip(640.0));
        let text_calls = probe.calls();
        reset_counters();

        for width in [640.0, 120.0, 900.0, 640.0] {
            arrange_strip(&presenter, width);
        }

        assert_eq!(measure_calls(), 0);
        assert_eq!(probe.calls(), text_calls);
        // Headers are never reduced: every pass arranges the content widths.
        let total: f32 = items
            .iter()
            .map(|item| item.arranged_width().unwrap())
            .sum();
        let natural: f32 = items
            .iter()
            .map(|item| item.measured_intrinsic_header_width(200.0).unwrap())
            .sum();
        assert!((total - natural).abs() < 0.001);
    }

    #[test]
    fn strip_width_changes_measure_no_text_and_keep_content_widths() {
        let probe = TextMeasureProbe::install();
        let (presenter, items) = connected_compact_strip(&["One", "A longer title"]);
        presenter.measure(strip(640.0));
        let text_calls = probe.calls();
        let natural: Vec<f32> = items
            .iter()
            .map(|item| item.measured_intrinsic_header_width(200.0).unwrap())
            .collect();

        // Compact headers are always measured at the same ceiling, so a strip-width change
        // re-measures no text and arranges the same content widths.
        for width in [300.0, 120.0, 900.0, 60.0] {
            presenter.measure(strip(width));
            arrange_strip(&presenter, width);
            for (item, natural) in items.iter().zip(&natural) {
                assert_eq!(item.arranged_width(), Some(*natural));
            }
        }
        assert_eq!(probe.calls(), text_calls);
    }

    #[test]
    fn header_mutation_is_refreshed_by_the_next_measure_not_by_arrange() {
        // Deterministic text widths: without a backend the result depends on the thread.
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = connected_compact_strip(&["First"]);
        let item = &items[0];
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        let short = item.arranged_width().unwrap();
        reset_counters();

        // The header change is picked up by the pending Measure, which (as in WinUI) always runs
        // before Arrange; `arrange_override` itself never measures.
        item.set_header("A substantially longer header".to_owned());
        assert_eq!(measure_calls(), 0);
        presenter.measure(strip(640.0));
        assert_eq!(measure_calls(), 1);
        arrange_strip(&presenter, 640.0);
        arrange_strip(&presenter, 640.0);
        assert_eq!(measure_calls(), 1);
        let long = item.arranged_width().unwrap();
        assert!(long > short);
        assert_eq!(item.measured_intrinsic_header_width(200.0), Some(long));
    }

    #[test]
    fn activation_reserves_the_reference_marker_slot_through_measure() {
        // WinUI.Dock collapses its ActiveIndicator while inactive, so the 4 px marker and 6 px gap
        // join the header only while active. The width change goes through Measure invalidation.
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = connected_compact_strip(&["Document"]);
        let item = &items[0];
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        let inactive = item.arranged_width().unwrap();
        reset_counters();

        item.set_active_document_marker_visible(true);
        assert_eq!(measure_calls(), 0);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert_eq!(item.arranged_width(), Some(inactive + 10.0));

        item.set_active_document_marker_visible(false);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert_eq!(item.arranged_width(), Some(inactive));
        assert_eq!(measure_calls(), 2);
    }

    #[test]
    fn hover_actions_keep_their_reserved_slot_width() {
        let (presenter, items) = connected_compact_strip(&["Document"]);
        presenter.set_close_button_presentation(CloseButtonPresentation::OnPointerOver);
        let item = &items[0];
        item.set_document_pin_action(true, Rc::new(|| {}));
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        let width = item.arranged_width().unwrap();

        for hovered in [true, false, true] {
            item.update_pointer_over(hovered);
            assert_eq!(item.pointer_over(), hovered);
            presenter.measure(strip(640.0));
            arrange_strip(&presenter, 640.0);
            assert_eq!(item.arranged_width(), Some(width));
        }
    }

    #[test]
    fn collapsed_headers_leave_the_strip_and_return_through_measure() {
        let (presenter, items) = connected_compact_strip(&["One", "Two"]);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        let first = items[0].arranged_width().unwrap();

        items[0].set_visibility(Visibility::Collapsed);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert_eq!(
            strip_x(&presenter, &items[1]) + items[1].header_overhang(),
            0.0
        );

        items[0].set_visibility(Visibility::Visible);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert_eq!(items[0].arranged_width(), Some(first));
        assert_eq!(
            strip_x(&presenter, &items[1]) + items[1].header_overhang(),
            first
        );
    }

    #[test]
    fn a_header_shown_again_after_another_change_matches_a_fresh_strip() {
        use crate::core::ui::layout_root;
        let _probe = TextMeasureProbe::install();
        let size = |width| Size {
            width,
            height: 200.0,
        };
        for mode in [TabWidthMode::SizeToContent, TabWidthMode::Equal] {
            let build = || {
                let (presenter, items) = titled_strip(&["One", "Two", "Three"], mode);
                presenter.set_selected_index(2);
                presenter.reconcile_items();
                let root: Rc<dyn UIElementExt> = presenter.clone();
                (presenter, items, root)
            };
            let (presenter, items, root) = build();
            layout_root(&root, size(260.0));
            items[1].set_visibility(Visibility::Collapsed);
            layout_root(&root, size(250.0));
            items[1].set_visibility(Visibility::Visible);
            layout_root(&root, size(250.0));

            let (fresh, fresh_items, fresh_root) = build();
            layout_root(&fresh_root, size(250.0));
            assert_eq!(
                strip_geometry(&presenter, &items),
                strip_geometry(&fresh, &fresh_items),
                "{mode:?}"
            );
            assert_eq!(baseline(&presenter), baseline(&fresh), "{mode:?}");
        }
    }

    /// A generic equal strip of `count` headers (100 px minimum each) in a `width` strip.
    fn generic_strip(
        count: usize,
        width: f32,
    ) -> (Rc<CustomTabStripPresenter>, Vec<Rc<CustomTabViewItem>>) {
        let presenter = CustomTabStripPresenter::new();
        let items: Vec<_> = (0..count).map(|_| CustomTabViewItem::new_item()).collect();
        presenter.set_items(items.clone());
        presenter.reconcile_items();
        presenter.measure(strip(width));
        arrange_strip(&presenter, width);
        (presenter, items)
    }

    /// The baseline rule's stretches in strip coordinates, empty ones left out.
    fn baseline(presenter: &CustomTabStripPresenter) -> Vec<(f32, f32)> {
        presenter
            .baseline_rules()
            .unwrap()
            .iter()
            .map(|rule| {
                let start = rule.arranged_offset().unwrap().x;
                (start, start + rule.arranged_width().unwrap())
            })
            .filter(|(start, end)| end > start)
            .collect()
    }

    fn select(presenter: &CustomTabStripPresenter, index: usize, width: f32) {
        presenter.set_selected_index(index);
        presenter.sync_property_update();
        presenter.measure(strip(width));
        arrange_strip(presenter, width);
    }

    /// The extent of every contour drawn for `item`: (width, bottom, filled). Backends skip what a
    /// clipped group draws outside its own size, so each contour must also lie inside its group.
    fn drawn_outline(item: &Rc<CustomTabViewItem>) -> Vec<(f32, f32, bool)> {
        use crate::core::graphics::{RenderCommand, RenderGroup, RenderTree};
        fn walk(group: &RenderGroup, out: &mut Vec<(f32, f32, bool)>) {
            for command in &group.commands {
                let (path, filled) = match command {
                    RenderCommand::FillPath { path, .. } => (path, true),
                    RenderCommand::StrokePath { path, .. } => (path, false),
                    _ => continue,
                };
                let bounds = path.bounds();
                let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
                assert!(
                    right <= group.size.width && bottom <= group.size.height,
                    "{bounds:?} outside {:?}",
                    group.size
                );
                out.push((bounds.width, bottom, filled));
            }
            group.children.iter().for_each(|child| walk(child, out));
        }
        let mut out = Vec::new();
        let item: Rc<dyn UIElementExt> = item.clone();
        walk(&RenderTree::new::<()>(&item).root, &mut out);
        out
    }

    #[test]
    fn the_selected_header_draws_one_outline_that_follows_its_width() {
        let (presenter, items) = generic_strip(3, 456.0);
        for (strip_width, outline) in [(456.0, 158.0), (606.0, 208.0), (456.0, 158.0)] {
            select(&presenter, 1, strip_width);
            assert_eq!(
                drawn_outline(&items[1]),
                [(outline, 32.0, true), (outline, 31.5, false)]
            );
            assert_eq!(drawn_outline(&items[0]), [], "only the selected header");
        }
    }

    #[test]
    fn a_fractional_content_width_rounds_up_to_whole_pixels() {
        let (presenter, items) = generic_strip(2, 900.0);
        presenter.set_tab_width_mode(TabWidthMode::SizeToContent);
        for item in &items {
            item.set_min_width(131.4);
        }
        presenter.measure(strip(900.0));
        arrange_strip(&presenter, 900.0);
        assert_eq!(items[0].arranged_width(), Some(132.0));
        assert_eq!(strip_x(&presenter, &items[1]).fract(), 0.0);
    }

    #[test]
    fn the_outline_does_not_keep_a_header_wide() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = generic_strip(1, 900.0);
        presenter.set_tab_width_mode(TabWidthMode::SizeToContent);
        items[0].set_header("A long document title".to_owned());
        presenter.measure(strip(900.0));
        arrange_strip(&presenter, 900.0);
        let long = items[0].arranged_width().unwrap();
        assert_eq!(
            drawn_outline(&items[0])[0].0,
            long,
            "drawn at the header's width"
        );
        items[0].set_header("Short".to_owned());
        presenter.measure(strip(900.0));
        arrange_strip(&presenter, 900.0);
        let short = items[0].arranged_width().unwrap();
        assert!(short < long, "{short} {long}");
        assert_eq!(drawn_outline(&items[0])[0].0, short);
    }

    /// The outline is refitted inside Measure, so asking the host for a layout there would run a
    /// second pass for every step of a live resize.
    #[test]
    fn refitting_the_outline_asks_for_no_second_layout_pass() {
        use crate::core::ui::{InvalidationKind, RelayoutHost};
        struct CountingHost(Rc<std::cell::Cell<usize>>);
        impl RelayoutHost for CountingHost {
            fn request_relayout(&self, _group: u64, _kind: InvalidationKind) {
                self.0.set(self.0.get() + 1);
            }
        }
        let requests = Rc::new(std::cell::Cell::new(0));
        let (presenter, items) = generic_strip(4, 900.0);
        select(&presenter, 1, 900.0);
        presenter
            .as_ui_element()
            .set_invalidate_host(Some(Rc::new(CountingHost(Rc::clone(&requests)))));
        for width in [700.0, 698.0, 640.0, 900.0] {
            presenter.measure(strip(width));
            arrange_strip(&presenter, width);
            assert_eq!(
                Some(drawn_outline(&items[1])[0].0),
                items[1].arranged_width()
            );
        }
        assert_eq!(requests.get(), 0);
        items[1].set_header("Renamed".to_owned());
        assert_ne!(requests.get(), 0, "changes outside layout still ask");
        presenter.as_ui_element().set_invalidate_host(None);
    }

    /// A connected strip whose equal headers are `width` wide.
    fn connected_strip(
        count: usize,
        width: f32,
    ) -> (Rc<CustomTabStripPresenter>, Vec<Rc<CustomTabViewItem>>) {
        use crate::core::graphics::Color;
        use crate::core::theme::{BackgroundBrushEnvironment, SeparatorBrushEnvironment};
        // Connected chrome draws in the theme's own brushes.
        let environment = crate::core::environment::application_environment();
        environment.set::<BackgroundBrushEnvironment>(BrushStyle::Value(Color::WHITE.into()));
        environment.set::<SeparatorBrushEnvironment>(BrushStyle::Value(Color::BLACK.into()));
        let (presenter, items) = generic_strip(count, width);
        presenter.apply_connected_chrome(true);
        for item in &items {
            item.apply_connected_chrome(true);
        }
        select(&presenter, 1, width);
        (presenter, items)
    }

    /// Selecting a narrow connected header changes no size, so the viewport keeps its Measure.
    #[test]
    fn a_newly_selected_connected_header_draws_its_outline_at_its_own_width() {
        for width in [600.0, 144.0] {
            let (presenter, items) = connected_strip(3, width);
            for selected in [2, 0, 1] {
                select(&presenter, selected, width);
                assert_eq!(
                    drawn_outline(&items[selected]).first().map(|line| line.0),
                    items[selected].arranged_width(),
                    "{selected} in {width}"
                );
            }
        }
    }

    #[test]
    fn a_squeezed_connected_header_never_leaves_a_hole_in_the_baseline() {
        // 12 px each: narrower than two full corners, but still outlined.
        let (presenter, items) = connected_strip(12, 144.0);
        let width = items[1].arranged_width().unwrap();
        assert!(width < 16.0, "{width}");
        assert_eq!(drawn_outline(&items[1])[0].0, width);
        let start = strip_x(&presenter, &items[1]);
        assert_eq!(baseline(&presenter), [(0.0, start), (start + width, 144.0)]);
        // No room for an outline: the rule stays closed.
        let (presenter, items) = connected_strip(24, 144.0);
        assert!(items[1].arranged_width().unwrap() < 9.0);
        assert_eq!(drawn_outline(&items[1]), []);
        assert_eq!(baseline(&presenter), [(0.0, 144.0)]);
        assert_eq!(presenter.page_joint().unwrap().arranged_width(), Some(0.0));
    }

    #[test]
    fn the_page_joint_reaches_a_scrolled_headers_cut_edge() {
        // The viewport shows 28..272. The first header, 28..136 with its feet, moves 50 px left.
        let (presenter, _) = generic_strip(6, 300.0);
        let joint = |presenter: &CustomTabStripPresenter| {
            let joint = presenter.page_joint().unwrap();
            let start = joint.arranged_offset().unwrap().x;
            (start, start + joint.arranged_width().unwrap())
        };
        assert_eq!(joint(&presenter), (33.0, 131.0), "between the feet");
        presenter.scroll_by(SCROLL_STEP);
        arrange_strip(&presenter, 300.0);
        assert_eq!(joint(&presenter), (28.0, 81.0), "up to the cut edge");
    }

    #[test]
    fn the_baseline_opens_exactly_at_the_selected_outline() {
        // Three 150 px headers whose outlines reach 4 px past them.
        let (presenter, _) = generic_strip(3, 456.0);
        presenter.set_leading_rule_width(8.0);
        for (selected, expected) in [
            (0, vec![(-8.0, -4.0), (154.0, 456.0)]),
            (1, vec![(-8.0, 146.0), (304.0, 456.0)]),
            // The last foot ends inside the strip, 2 px before its end.
            (2, vec![(-8.0, 296.0), (454.0, 456.0)]),
            // No selected header: one unbroken rule.
            (9, vec![(-8.0, 456.0)]),
        ] {
            select(&presenter, selected, 456.0);
            assert_eq!(baseline(&presenter), expected, "selected {selected}");
        }
    }

    #[test]
    fn the_baseline_follows_the_scrolled_selection_within_the_viewport() {
        // The viewport shows 32..268 of the strip; its feet may reach 4 px further.
        let (presenter, _) = generic_strip(6, 300.0);
        assert_eq!(baseline(&presenter), [(0.0, 28.0), (136.0, 300.0)]);
        presenter.scroll_by(SCROLL_STEP);
        arrange_strip(&presenter, 300.0);
        assert_eq!(baseline(&presenter), [(0.0, 28.0), (86.0, 300.0)]);
        presenter.scroll_by(SCROLL_STEP * 2.0);
        arrange_strip(&presenter, 300.0);
        assert_eq!(baseline(&presenter), [(0.0, 300.0)], "scrolled out of view");
    }

    #[test]
    fn the_baseline_and_the_page_joint_follow_the_strip_position() {
        let (presenter, _) = generic_strip(3, 456.0);
        for (position, rule_y, joint_y) in [
            (
                TabStripPosition::Top,
                TAB_STRIP_HEIGHT - 1.0,
                TAB_STRIP_HEIGHT - 1.0,
            ),
            (TabStripPosition::Bottom, 0.0, -1.0),
        ] {
            presenter.set_tab_strip_position(position);
            presenter.sync_property_update();
            presenter.measure(strip(456.0));
            arrange_strip(&presenter, 456.0);
            for rule in presenter.baseline_rules().unwrap() {
                assert_eq!(rule.arranged_offset().unwrap().y, rule_y);
                assert_eq!(rule.arranged_height(), Some(1.0));
            }
            // The joint covers the header's opening onto the page, one pixel into each.
            let joint = presenter.page_joint().unwrap();
            assert_eq!(joint.arranged_offset(), Some(Point { x: 1.0, y: joint_y }));
            assert_eq!(joint.arranged_width(), Some(148.0));
            assert_eq!(joint.arranged_height(), Some(2.0));
        }
    }

    #[test]
    fn strip_chrome_is_not_clipped_hit_or_counted_as_an_item() {
        let (presenter, items) = generic_strip(3, 456.0);
        assert!(
            !presenter.clip_to_bounds(),
            "the first foot reaches outside"
        );
        for chrome in presenter
            .baseline_rules()
            .unwrap()
            .into_iter()
            .chain(presenter.page_joint())
        {
            assert!(!chrome.hit_test_visible());
        }
        assert_eq!(presenter.items().len(), items.len());
        assert_eq!(presenter.tab_insertion_boundary(0).unwrap().x, 0.0);
    }

    #[test]
    fn an_overflowing_generic_strip_scrolls_by_fifty_within_bounds() {
        // 6 × 100 px headers in a 300 px strip: the viewport is 300 − 2 × 32 = 236 wide, so the
        // scrollable width is 600 − 236 = 364 (WinUI TabView).
        let (presenter, items) = generic_strip(6, 300.0);
        assert!(presenter.is_overflowing());
        let (backward, forward) = presenter.scroll_buttons().unwrap();
        assert_eq!(backward.visibility(), Visibility::Visible);
        assert_eq!(forward.visibility(), Visibility::Visible);
        assert_eq!(presenter.scroll_offset(), 0.0);
        assert!(!backward.is_action_enabled());
        assert!(forward.is_action_enabled());
        let first_x = strip_x(&presenter, &items[0]);

        presenter.scroll_by(SCROLL_STEP);
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), 50.0);
        assert_eq!(strip_x(&presenter, &items[0]), first_x - 50.0);
        assert!(backward.is_action_enabled());

        for _ in 0..10 {
            presenter.scroll_by(SCROLL_STEP);
        }
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), 364.0);
        assert!(!forward.is_action_enabled());
        presenter.scroll_by(-1000.0);
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), 0.0);

        // The insertion point follows the scrolled headers.
        presenter.scroll_by(SCROLL_STEP * 2.0);
        arrange_strip(&presenter, 300.0);
        let boundary = presenter.tab_insertion_boundary(2).unwrap().x;
        assert_eq!(boundary, SCROLL_BUTTON_WIDTH + 200.0 - 100.0);
        // Header 2 spans boundary..boundary + 100: before its midpoint inserts at 2, after at 3.
        assert_eq!(
            presenter.tab_insertion_index_at(Point {
                x: boundary + 10.0,
                y: 1.0
            }),
            Some(2)
        );
        assert_eq!(
            presenter.tab_insertion_index_at(Point {
                x: boundary + 60.0,
                y: 1.0
            }),
            Some(3)
        );
    }

    #[test]
    fn a_fitting_generic_strip_shows_no_scroll_buttons_and_does_not_scroll() {
        let (presenter, _) = generic_strip(2, 640.0);
        assert!(!presenter.is_overflowing());
        let (backward, forward) = presenter.scroll_buttons().unwrap();
        assert_eq!(backward.visibility(), Visibility::Collapsed);
        assert_eq!(forward.visibility(), Visibility::Collapsed);
        presenter.scroll_by(SCROLL_STEP);
        assert_eq!(presenter.scroll_offset(), 0.0);
    }

    #[test]
    fn selecting_a_hidden_tab_brings_it_into_view() {
        let (presenter, _) = generic_strip(6, 300.0);
        presenter.set_selected_index(5);
        presenter.sync_property_update();
        presenter.measure(strip(300.0));
        arrange_strip(&presenter, 300.0);
        // The last header (500..600) ends exactly at the viewport's end.
        assert_eq!(presenter.scroll_offset(), 600.0 - 236.0);
        presenter.set_selected_index(0);
        presenter.sync_property_update();
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), 0.0);
    }

    #[test]
    fn a_wheel_step_scrolls_an_overflowing_strip() {
        let (presenter, _) = generic_strip(6, 300.0);
        let args = crate::core::input::RoutedEventArgs::default();
        let wheel = |delta_y: f32| crate::core::input::PointerWheelEventArgs {
            position: Point { x: 100.0, y: 10.0 },
            delta_x: 0.0,
            delta_y,
            modifiers: Default::default(),
        };
        let target: Rc<dyn UIElementExt> = presenter.clone();
        crate::core::ui::dispatch_routed(
            &target,
            "on_pointer_wheel_changed",
            &wheel(-120.0),
            &args,
        );
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), SCROLL_STEP);
        assert!(args.handled.get());
        let args = crate::core::input::RoutedEventArgs::default();
        crate::core::ui::dispatch_routed(&target, "on_pointer_wheel_changed", &wheel(120.0), &args);
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), 0.0);
    }

    #[test]
    fn a_connected_strip_overflows_without_scrolling_like_winui_dock() {
        let _probe = TextMeasureProbe::install();
        let (presenter, _) =
            connected_compact_strip(&["Solution Explorer", "A substantially longer header"]);
        presenter.measure(strip(160.0));
        arrange_strip(&presenter, 160.0);
        assert!(!presenter.is_overflowing());
        let (backward, _) = presenter.scroll_buttons().unwrap();
        assert_eq!(backward.visibility(), Visibility::Collapsed);
        assert!(presenter.measured_size().unwrap().width > 160.0);
    }

    /// A generic strip in WinUI `Compact` mode, each header with an icon.
    fn generic_compact_strip(
        headers: &[&str],
    ) -> (Rc<CustomTabStripPresenter>, Vec<Rc<CustomTabViewItem>>) {
        use crate::CustomTabViewItemExt;
        let presenter = CustomTabStripPresenter::new();
        let items: Vec<_> = headers
            .iter()
            .map(|header| {
                let item = CustomTabViewItem::new_item();
                item.set_header((*header).to_owned());
                item.set_icon(Some(crate::core::graphics::IconSource::System(
                    crate::core::graphics::SystemIcon::Add,
                )));
                item
            })
            .collect();
        presenter.set_items(items.clone());
        presenter.set_tab_width_mode(TabWidthMode::Compact);
        presenter.reconcile_items();
        (presenter, items)
    }

    #[test]
    fn compact_mode_shows_only_the_selected_title_like_winui() {
        let _probe = TextMeasureProbe::install();
        let titles = ["Overview", "Inspector", "Activity"];
        let (presenter, items) = generic_compact_strip(&titles);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        let unselected = items[1].arranged_width().unwrap();
        assert!(items[0].arranged_width().unwrap() > unselected);
        assert_eq!(items[2].arranged_width(), Some(unselected));

        // Selecting another tab swaps which header shows its title; the strip matches a fresh one.
        presenter.set_selected_index(1);
        presenter.sync_property_update();
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        let (fresh, fresh_items) = generic_compact_strip(&titles);
        fresh.set_selected_index(1);
        fresh.sync_property_update();
        fresh.measure(strip(640.0));
        arrange_strip(&fresh, 640.0);
        for (item, fresh_item) in items.iter().zip(&fresh_items) {
            assert_eq!(item.arranged_width(), fresh_item.arranged_width());
            assert_eq!(strip_x(&presenter, item), strip_x(&fresh, fresh_item));
        }
        assert!(items[1].arranged_width().unwrap() > unselected);
        assert_eq!(items[0].arranged_width(), Some(unselected));
    }

    #[test]
    fn size_to_content_and_connected_compact_keep_every_title() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = generic_compact_strip(&["Overview", "Inspector"]);
        presenter.set_tab_width_mode(TabWidthMode::SizeToContent);
        presenter.sync_property_update();
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert!(items[1].arranged_width().unwrap() > "Inspector".len() as f32 * 7.0);

        // Docking's connected strip keeps titles in Compact, like WinUI.Dock's template.
        let (connected, connected_items) = connected_compact_strip(&["Overview", "Inspector"]);
        connected.set_tab_width_mode(TabWidthMode::Compact);
        connected.sync_property_update();
        connected.measure(strip(640.0));
        arrange_strip(&connected, 640.0);
        assert!(connected_items[1].arranged_width().unwrap() > "Inspector".len() as f32 * 7.0);
    }

    fn strip_geometry(
        presenter: &CustomTabStripPresenter,
        items: &[Rc<CustomTabViewItem>],
    ) -> (Vec<(f32, Option<f32>)>, bool) {
        (
            items
                .iter()
                .map(|item| (strip_x(presenter, item), item.arranged_width()))
                .collect(),
            presenter.is_overflowing(),
        )
    }

    fn titled_strip(
        titles: &[&str],
        mode: TabWidthMode,
    ) -> (Rc<CustomTabStripPresenter>, Vec<Rc<CustomTabViewItem>>) {
        let presenter = CustomTabStripPresenter::new();
        let items: Vec<_> = titles
            .iter()
            .map(|title| {
                let item = CustomTabViewItem::new_item();
                item.set_header((*title).to_owned());
                item
            })
            .collect();
        presenter.set_items(items.clone());
        presenter.set_tab_width_mode(mode);
        presenter.reconcile_items();
        (presenter, items)
    }

    #[test]
    fn width_mode_changes_match_fresh_strips_at_the_same_size() {
        // The viewport measures the headers from the strip's mode, so a mode change must reach
        // its Measure even though its constraint is unchanged.
        let _probe = TextMeasureProbe::install();
        for (titles, width) in [
            (vec!["One", "Two"], 480.0),
            (
                vec![
                    "A long first title",
                    "A long second title",
                    "A long third title",
                    "A long fourth title",
                ],
                300.0,
            ),
        ] {
            let (presenter, items) = titled_strip(&titles, TabWidthMode::Equal);
            presenter.measure(strip(width));
            arrange_strip(&presenter, width);
            for mode in [
                TabWidthMode::SizeToContent,
                TabWidthMode::Equal,
                TabWidthMode::Compact,
                TabWidthMode::Equal,
            ] {
                presenter.set_tab_width_mode(mode);
                presenter.sync_property_update();
                presenter.measure(strip(width));
                arrange_strip(&presenter, width);
                let (fresh, fresh_items) = titled_strip(&titles, mode);
                fresh.measure(strip(width));
                arrange_strip(&fresh, width);
                assert_eq!(
                    strip_geometry(&presenter, &items),
                    strip_geometry(&fresh, &fresh_items),
                    "{mode:?} at {width}"
                );
            }
        }
    }

    #[test]
    fn overflow_follows_the_arranged_width_in_both_directions() {
        // Measured at 640, two equal headers take 240 each (480); arranged at 300 they overflow
        // and the strip scrolls without a new Measure.
        let (presenter, items) = generic_strip(2, 640.0);
        assert!(!presenter.is_overflowing());
        presenter.set_selected_index(1);
        presenter.sync_property_update();
        arrange_strip(&presenter, 300.0);
        assert!(presenter.is_overflowing());
        let (backward, forward) = presenter.scroll_buttons().unwrap();
        assert_eq!(backward.visibility(), Visibility::Visible);
        assert_eq!(forward.visibility(), Visibility::Visible);
        // The selected second header (240..480) is wider than the 236-wide viewport: its start
        // is shown.
        assert_eq!(presenter.scroll_offset(), 240.0);
        assert_eq!(
            strip_x(&presenter, &items[1]) + crate::custom_tab_view_item::GENERIC_HEADER_OVERHANG,
            SCROLL_BUTTON_WIDTH + 240.0 - presenter.scroll_offset()
        );

        // Measured narrow (overflowing), arranged wide: no overflow, no buttons, no offset.
        let (presenter, _) = generic_strip(6, 300.0);
        assert!(presenter.is_overflowing());
        arrange_strip(&presenter, 2000.0);
        assert!(!presenter.is_overflowing());
        let (backward, _) = presenter.scroll_buttons().unwrap();
        assert_eq!(backward.visibility(), Visibility::Collapsed);
        assert_eq!(presenter.scroll_offset(), 0.0);

        // Connected strips stay clipped and never scroll.
        let _probe = TextMeasureProbe::install();
        let (connected, _) = connected_compact_strip(&["Solution Explorer", "Git Changes"]);
        connected.measure(strip(640.0));
        arrange_strip(&connected, 60.0);
        assert!(!connected.is_overflowing());
    }

    #[test]
    fn a_disabled_scroll_button_ignores_activate_and_reports_disabled() {
        use crate::core::accessibility::AccessibilityAction;
        let (presenter, _) = generic_strip(6, 300.0);
        let (backward, forward) = presenter.scroll_buttons().unwrap();
        assert!(!backward.is_action_enabled());
        assert!(
            backward
                .intrinsic_accessibility_semantics()
                .is_some_and(|semantics| semantics.state.disabled)
        );
        assert!(forward.is_action_enabled());
        backward.invoke_accessibility_action(AccessibilityAction::Activate);
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), 0.0);

        forward.invoke_accessibility_action(AccessibilityAction::Activate);
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), SCROLL_STEP);
        assert!(backward.is_action_enabled() && forward.is_action_enabled());
        assert!(
            backward
                .intrinsic_accessibility_semantics()
                .is_some_and(|semantics| !semantics.state.disabled)
        );

        presenter.scroll_by(10_000.0);
        arrange_strip(&presenter, 300.0);
        assert!(!forward.is_action_enabled());
        forward.invoke_accessibility_action(AccessibilityAction::Activate);
        arrange_strip(&presenter, 300.0);
        assert_eq!(presenter.scroll_offset(), 364.0);
    }

    #[test]
    fn icon_close_slot_and_marker_changes_match_a_fresh_strip() {
        use crate::CustomTabViewItemExt;
        let _probe = TextMeasureProbe::install();
        let titles = ["Solution Explorer", "Git Changes"];
        let mutate = |item: &CustomTabViewItem| {
            item.set_icon(Some(crate::core::graphics::IconSource::System(
                crate::core::graphics::SystemIcon::Add,
            )));
            item.set_closable(false);
            item.set_active_document_marker_visible(true);
        };
        for connected in [true, false] {
            let build = || {
                let (presenter, items) = titled_strip(&titles, TabWidthMode::SizeToContent);
                presenter.apply_connected_chrome(connected);
                (presenter, items)
            };
            let (presenter, items) = build();
            presenter.measure(strip(160.0));
            arrange_strip(&presenter, 160.0);
            mutate(&items[1]);
            let (fresh, fresh_items) = build();
            mutate(&fresh_items[1]);
            for width in [160.0, 900.0] {
                presenter.measure(strip(width));
                arrange_strip(&presenter, width);
                fresh.measure(strip(width));
                arrange_strip(&fresh, width);
                assert_eq!(
                    strip_geometry(&presenter, &items),
                    strip_geometry(&fresh, &fresh_items),
                    "connected {connected} at {width}"
                );
            }
        }
    }

    /// A strip of titled headers, 300 wide, that overflows its 236 px viewport.
    fn overflowing_titles(
        titles: &[&str],
        selected: usize,
    ) -> (Rc<CustomTabStripPresenter>, Vec<Rc<CustomTabViewItem>>) {
        let (presenter, items) = titled_strip(titles, TabWidthMode::SizeToContent);
        presenter.measure(strip(300.0));
        arrange_strip(&presenter, 300.0);
        select(&presenter, selected, 300.0);
        assert!(presenter.is_overflowing());
        (presenter, items)
    }

    fn retitle(
        presenter: &CustomTabStripPresenter,
        items: &[Rc<CustomTabViewItem>],
        titles: &[(usize, &str)],
    ) {
        for (index, title) in titles {
            items[*index].set_header((*title).to_owned());
        }
        presenter.measure(strip(300.0));
        arrange_strip(presenter, 300.0);
    }

    /// Start and end of a header within the viewport.
    fn in_viewport(
        presenter: &CustomTabStripPresenter,
        items: &[Rc<CustomTabViewItem>],
        index: usize,
    ) -> (f32, f32) {
        // The outline's feet reach beyond the logical header.
        let width = |item: &Rc<CustomTabViewItem>| {
            item.arranged_width().unwrap() - 2.0 * item.header_overhang()
        };
        let start = items[..index].iter().map(width).sum::<f32>() - presenter.scroll_offset();
        (start, start + width(&items[index]))
    }

    const TITLES: [&str; 5] = [
        "First tab",
        "Second tab",
        "Third tab",
        "Fourth tab",
        "Fifth tab",
    ];

    #[test]
    fn a_header_width_change_keeps_the_selected_header_in_view() {
        let _probe = TextMeasureProbe::install();
        let changes: [(&str, &[(usize, &str)]); 5] = [
            ("wider before", &[(0, "First tab with a longer title")]),
            ("narrower before", &[(0, "1")]),
            ("wider selected", &[(2, "Third tab, longer")]),
            ("wider after", &[(3, "Fourth tab with a longer title")]),
            ("the same sum", &[(0, "First tab, longer"), (4, "5")]),
        ];
        for (name, titles) in changes {
            // The selected header ends at the viewport's end, or starts at its start.
            for first in [0, 4] {
                let (presenter, items) = overflowing_titles(&TITLES, first);
                select(&presenter, 2, 300.0);
                retitle(&presenter, &items, titles);
                let (start, end) = in_viewport(&presenter, &items, 2);
                assert!(
                    start >= 0.0 && end <= 236.0,
                    "{name} from {first}: {start}..{end}"
                );
            }
        }
    }

    #[test]
    fn the_baseline_follows_headers_that_change_within_the_same_sum() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = titled_strip(&TITLES, TabWidthMode::SizeToContent);
        presenter.measure(strip(900.0));
        arrange_strip(&presenter, 900.0);
        select(&presenter, 2, 900.0);
        items[0].set_header("First tab, longer".to_owned());
        items[4].set_header("5".to_owned());
        presenter.measure(strip(900.0));
        arrange_strip(&presenter, 900.0);

        let (fresh, _) = titled_strip(
            &[
                "First tab, longer",
                "Second tab",
                "Third tab",
                "Fourth tab",
                "5",
            ],
            TabWidthMode::SizeToContent,
        );
        select(&fresh, 2, 900.0);
        assert!(!presenter.is_overflowing());
        assert_eq!(baseline(&presenter), baseline(&fresh));
    }

    #[test]
    fn only_a_width_change_ends_the_users_scrolling() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = overflowing_titles(&TITLES, 4);
        presenter.scroll_by(-1000.0);
        arrange_strip(&presenter, 300.0);
        // Another layout, a hover and a title of the same width keep the scroll position.
        presenter.measure(strip(300.0));
        arrange_strip(&presenter, 300.0);
        items[1].update_pointer_over(true);
        retitle(&presenter, &items, &[(0, "tsriF tab")]);
        assert_eq!(presenter.scroll_offset(), 0.0);

        let changes: [(&str, usize, &[(usize, &str)]); 4] = [
            ("before", 4, &[(0, "First tab, longer")]),
            ("after", 0, &[(4, "5")]),
            (
                "two before, same sum",
                4,
                &[(0, "First tab, longer"), (1, "Se")],
            ),
            (
                "two after, same sum",
                0,
                &[(3, "Fourth tab, longer"), (4, "F")],
            ),
        ];
        for (name, selected, titles) in changes {
            let (presenter, items) = overflowing_titles(&TITLES, selected);
            let total = || {
                let header = |item: &Rc<CustomTabViewItem>| item.arranged_width().unwrap();
                items.iter().map(header).sum::<f32>()
            };
            let before = total();
            presenter.scroll_by(if selected == 0 { 1000.0 } else { -1000.0 });
            arrange_strip(&presenter, 300.0);
            retitle(&presenter, &items, titles);
            assert_eq!(total() == before, name.ends_with("same sum"), "{name}");
            let (start, end) = in_viewport(&presenter, &items, selected);
            assert!(start >= 0.0 && end <= 236.0, "{name}: {start}..{end}");
        }
    }

    #[test]
    fn a_width_change_settles_in_one_pass_of_the_layout_root() {
        use crate::core::ui::layout_root;
        let _probe = TextMeasureProbe::install();
        let size = Size {
            width: 308.0,
            height: 200.0,
        };
        let cases: [&[(usize, &str)]; 3] = [
            &[(0, "First tab, longer")],
            &[(0, "First tab, longer"), (4, "5")],
            &[(0, "First tab, longer"), (1, "Se")],
        ];
        for titles in cases {
            let (presenter, items) = titled_strip(&TITLES, TabWidthMode::SizeToContent);
            let root: Rc<dyn UIElementExt> = presenter.clone();
            layout_root(&root, size);
            presenter.set_selected_index(2);
            presenter.reconcile_items();
            layout_root(&root, size);
            for (index, title) in titles {
                items[*index].set_header((*title).to_owned());
            }
            let host = Rc::new(CountingHost(Cell::new(0)));
            root.as_ui_element().set_invalidate_host(Some(host.clone()));
            layout_root(&root, size);
            root.as_ui_element().set_invalidate_host(None);
            assert_eq!(host.0.get(), 0, "{titles:?}");

            let (fresh, fresh_items) = titled_strip(&TITLES, TabWidthMode::SizeToContent);
            for (index, title) in titles {
                fresh_items[*index].set_header((*title).to_owned());
            }
            let fresh_root: Rc<dyn UIElementExt> = fresh.clone();
            layout_root(&fresh_root, size);
            fresh.set_selected_index(2);
            fresh.reconcile_items();
            layout_root(&fresh_root, size);
            let (start, end) = in_viewport(&presenter, &items, 2);
            assert!(start >= 0.0 && end <= 244.0, "{titles:?}: {start}..{end}");
            assert_eq!(baseline(&presenter), baseline(&fresh), "{titles:?}");
        }
    }

    #[test]
    fn an_explicit_item_width_is_the_headers_whole_width_in_every_mode() {
        let _probe = TextMeasureProbe::install();
        for mode in ALL_MODES {
            for width in [60.0, 70.5, 150.0, 300.0] {
                let (presenter, items) = titled_strip(&TITLES[..3], mode);
                items[1].set_width(width);
                presenter.measure(strip(900.0));
                arrange_strip(&presenter, 900.0);
                select(&presenter, 1, 900.0);
                let start = strip_x(&presenter, &items[1]);
                assert_eq!(items[1].arranged_width(), Some(width));
                assert_eq!(drawn_outline(&items[1])[0].0, width);
                // The next header's own overhang reaches back under this one's.
                let next = strip_x(&presenter, &items[2]) + 2.0 * items[1].header_overhang();
                assert_eq!(next, start + width, "{mode:?} {width}");
                let rules = baseline(&presenter);
                assert_eq!((rules[0].1, rules[1].0), (start, start + width));
            }
        }
    }

    struct CountingHost(Cell<usize>);
    impl crate::core::ui::RelayoutHost for CountingHost {
        fn request_relayout(&self, _group: u64, _kind: crate::core::ui::InvalidationKind) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn insertion_edges_skip_collapsed_headers() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = titled_strip(&TITLES[..3], TabWidthMode::Equal);
        let lay_out = || {
            presenter.measure(strip(900.0));
            arrange_strip(&presenter, 900.0);
        };
        for hidden in 0..3 {
            items[hidden].set_visibility(Visibility::Collapsed);
            lay_out();
            let edges: Vec<_> = (0..=3)
                .map(|index| presenter.tab_insertion_boundary(index).unwrap())
                .collect();
            let expected = match hidden {
                0 => [0.0, 0.0, 240.0, 480.0],
                1 => [0.0, 240.0, 240.0, 480.0],
                _ => [0.0, 240.0, 480.0, 480.0],
            };
            assert_eq!(
                edges.iter().map(|edge| edge.x).collect::<Vec<_>>(),
                expected
            );
            assert!(edges.iter().all(|edge| edge.height > 0.0), "{edges:?}");
            // Left of the first visible header's middle inserts before that header.
            let first = if hidden == 0 { 1 } else { 0 };
            let y = edges[0].y + 1.0;
            let index = |x| presenter.tab_insertion_index_at(Point { x, y });
            assert_eq!((index(0.0), index(800.0)), (Some(first), Some(3)));
            items[hidden].set_visibility(Visibility::Visible);
        }
        for item in &items {
            item.set_visibility(Visibility::Collapsed);
        }
        lay_out();
        let edge = presenter.tab_insertion_boundary(0).unwrap();
        assert_eq!((edge.x, edge.height), (0.0, TAB_STRIP_HEIGHT));
        assert_eq!(
            presenter.tab_insertion_index_at(Point { x: 800.0, y: 16.0 }),
            Some(0)
        );

        // Scrolled to its end, a strip has headers left of where a collapsed one is arranged.
        let (presenter, items) = overflowing_titles(&TITLES, 4);
        items[0].set_visibility(Visibility::Collapsed);
        retitle(&presenter, &items, &[]);
        presenter.scroll_by(1000.0);
        arrange_strip(&presenter, 300.0);
        assert!(presenter.is_overflowing());
        let index = presenter.tab_insertion_index_at(Point { x: 20.0, y: 16.0 });
        assert!(index > Some(1), "{index:?}");
    }

    const ALL_MODES: [TabWidthMode; 3] = [
        TabWidthMode::Equal,
        TabWidthMode::SizeToContent,
        TabWidthMode::Compact,
    ];

    #[test]
    fn a_tab_resized_to_its_own_width_and_selected_keeps_an_outline() {
        use crate::core::ui::layout_root;
        let _probe = TextMeasureProbe::install();
        let size = Size {
            width: 620.0,
            height: 200.0,
        };
        for mode in ALL_MODES {
            let (presenter, items) = titled_strip(&TITLES[..3], mode);
            for item in &items {
                item.set_width(150.0);
            }
            let root: Rc<dyn UIElementExt> = presenter.clone();
            layout_root(&root, size);
            items[1].set_width(150.0);
            presenter.set_selected_index(1);
            presenter.sync_property_update();
            layout_root(&root, size);
            assert_eq!(drawn_outline(&items[1])[0].0, 150.0, "{mode:?}");
        }
    }

    #[test]
    fn a_width_still_to_be_animated_keeps_the_header_as_it_is() {
        use crate::core::ui::{
            Animation, AnimationFrameHost, AnimationRuntime, layout_root, with_animation,
        };
        struct Frames(Rc<AnimationRuntime>);
        impl AnimationFrameHost for Frames {
            fn animation_runtime(&self) -> Rc<AnimationRuntime> {
                self.0.clone()
            }
            fn request_animation_frame(&self) {}
        }
        let _probe = TextMeasureProbe::install();
        let size = Size {
            width: 900.0,
            height: 200.0,
        };
        for mode in ALL_MODES {
            let (presenter, items) = titled_strip(&TITLES[..3], mode);
            let root: Rc<dyn UIElementExt> = presenter.clone();
            let host = Rc::new(Frames(AnimationRuntime::new()));
            root.as_ui_element()
                .set_animation_frame_host(Some(host.clone()));
            layout_root(&root, size);
            let before = strip_geometry(&presenter, &items);
            with_animation(
                Animation::linear(std::time::Duration::from_millis(100)),
                || items[1].set_width(200.0),
            );
            // Something else arranges the strip before the animation's first frame.
            presenter.invalidate_arrange();
            layout_root(&root, size);
            assert_eq!(strip_geometry(&presenter, &items), before, "{mode:?}");
            root.as_ui_element().set_animation_frame_host(None);
        }
    }

    #[test]
    fn a_width_between_the_overhangs_and_a_whole_pixel_is_kept() {
        let _probe = TextMeasureProbe::install();
        for mode in ALL_MODES {
            for (width, slot) in [(5.0, 8.5), (8.0, 8.5), (8.5, 8.5), (8.75, 8.75), (9.0, 9.0)] {
                let (presenter, items) = titled_strip(&TITLES[..3], mode);
                items[1].set_width(width);
                presenter.measure(strip(900.0));
                arrange_strip(&presenter, 900.0);
                select(&presenter, 1, 900.0);
                let start = strip_x(&presenter, &items[1]);
                let next = strip_x(&presenter, &items[2]) + 2.0 * items[1].header_overhang();
                assert_eq!(next, start + slot, "{mode:?} {width}");
                if width < 9.0 {
                    // No outline to meet, so the baseline stays closed.
                    assert_eq!(baseline(&presenter), [(0.0, 900.0)], "{mode:?} {width}");
                }
            }
        }
    }

    #[test]
    fn a_width_equal_to_the_desired_one_reaches_the_strip() {
        use crate::core::ui::layout_root;
        let _probe = TextMeasureProbe::install();
        let size = Size {
            width: 620.0,
            height: 200.0,
        };
        for mode in ALL_MODES {
            for pinned in 0..3 {
                let build = || {
                    let (presenter, items) = titled_strip(&TITLES[..3], mode);
                    presenter.set_selected_index(0);
                    presenter.reconcile_items();
                    let root: Rc<dyn UIElementExt> = presenter.clone();
                    (presenter, items, root)
                };
                let (presenter, items, root) = build();
                layout_root(&root, size);
                let width = items[pinned].measured_size().unwrap().width;
                items[pinned].set_width(width);
                let host = Rc::new(CountingHost(Cell::new(0)));
                root.as_ui_element().set_invalidate_host(Some(host.clone()));
                layout_root(&root, size);
                root.as_ui_element().set_invalidate_host(None);
                assert_eq!(host.0.get(), 0, "{mode:?} {pinned} asks for no other pass");

                let (fresh, fresh_items, fresh_root) = build();
                fresh_items[pinned].set_width(width);
                layout_root(&fresh_root, size);
                let name = format!("{mode:?} {pinned}");
                assert_eq!(
                    strip_geometry(&presenter, &items),
                    strip_geometry(&fresh, &fresh_items),
                    "{name}"
                );
                assert_eq!(baseline(&presenter), baseline(&fresh), "{name}");
            }
        }
    }

    #[test]
    fn an_extreme_item_width_keeps_the_strip_in_order() {
        let _probe = TextMeasureProbe::install();
        for mode in ALL_MODES {
            for width in [0.0, 5.0, 8.0, f32::NAN, f32::INFINITY] {
                let (presenter, items) = titled_strip(&TITLES[..3], mode);
                items[1].set_width(width);
                presenter.measure(strip(900.0));
                arrange_strip(&presenter, 900.0);
                let x = |index: usize| strip_x(&presenter, &items[index]);
                assert!(x(1) < x(2) && x(2).is_finite(), "{mode:?} {width}");
                assert!(!presenter.is_overflowing(), "{mode:?} {width}");
            }
        }
    }

    #[test]
    fn a_collapsed_selected_header_does_not_move_the_scroll_position() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = overflowing_titles(&TITLES, 4);
        items[4].set_visibility(Visibility::Collapsed);
        retitle(&presenter, &items, &[]);
        presenter.scroll_by(-1000.0);
        arrange_strip(&presenter, 300.0);
        retitle(&presenter, &items, &[(0, "First tab, longer")]);
        assert!(presenter.is_overflowing());
        assert_eq!(presenter.scroll_offset(), 0.0);
    }

    #[test]
    fn an_explicit_item_width_matches_a_fresh_strip() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = overflowing_titles(&TITLES, 4);
        // The item's DesiredSize stays the same, so the strip is not measured again.
        let width = items[0].measured_size().unwrap().width;
        items[0].set_width(width);
        retitle(&presenter, &items, &[]);

        let (fresh, fresh_items) = titled_strip(&TITLES, TabWidthMode::SizeToContent);
        fresh_items[0].set_width(width);
        select(&fresh, 4, 300.0);
        assert_eq!(
            strip_geometry(&presenter, &items),
            strip_geometry(&fresh, &fresh_items)
        );
        assert_eq!(presenter.scroll_offset(), fresh.scroll_offset());
    }

    #[test]
    fn a_header_wider_than_the_viewport_keeps_showing_its_start() {
        let _probe = TextMeasureProbe::install();
        let (presenter, items) = overflowing_titles(&TITLES, 2);
        let wide = "A title that is a good deal wider than the viewport of this strip";
        retitle(&presenter, &items, &[(2, wide)]);
        for title in ["First", "First tab", "First tab!", "1"] {
            retitle(&presenter, &items, &[(0, title)]);
            let (start, end) = in_viewport(&presenter, &items, 2);
            assert!(end - start > 236.0);
            assert_eq!(start, 0.0, "{title}");
        }
    }
}
