use super::core::base::{Point, Rect, Size};
use super::core::layout::Visibility;
use super::core::ui::{LayoutExt, UIElementExt};
use super::{
    ChromeIcon, CloseButtonPresentation, CustomTabCloseButton, CustomTabCloseButtonExt,
    CustomTabViewItem, TabStripPosition,
};
#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

const TAB_STRIP_HEIGHT: f32 = 32.0;
const TAB_STRIP_FRAME_INSET: f32 = 0.0;
const TAB_HEADER_MAX_WIDTH: f32 = 200.0;
/// Natural-width ceiling of a generic compact header.
const GENERIC_COMPACT_MAX_WIDTH: f32 = 240.0;
/// Gap between the last tab header and the add button (Issue #334).
const ADD_BUTTON_GAP: f32 = 4.0;
/// Add-button slot width: the standard WinUI 3 TabView's 32×24 button, 24×24 in connected chrome.
const ADD_BUTTON_WIDTH: f32 = 32.0;
const CONNECTED_ADD_BUTTON_WIDTH: f32 = 24.0;

/// Inputs that decide a tab header's natural width. The available strip width is deliberately not
/// one of them: compact headers are measured against the fixed canonical ceiling, so a strip-width
/// change only reallocates widths.
#[derive(Clone, Copy, PartialEq)]
struct TabMeasureInputs {
    measure_width: f32,
    height: f32,
    compact: bool,
    connected: bool,
    tab_strip_position: TabStripPosition,
    close_button_presentation: CloseButtonPresentation,
}

/// Natural header widths captured by the last Measure pass. Arrange reads them without measuring;
/// Measure reuses them while every item still holds the DesiredSize it had when they were
/// captured.
struct MeasuredTabStripPass {
    item_identities: Vec<Weak<CustomTabViewItem>>,
    layouts: Vec<Option<Size>>,
    inputs: TabMeasureInputs,
    natural_widths: Vec<f32>,
}

impl MeasuredTabStripPass {
    fn same_items(&self, items: &[Rc<CustomTabViewItem>]) -> bool {
        self.item_identities.len() == items.len()
            && self
                .item_identities
                .iter()
                .zip(items)
                .all(|(identity, item)| {
                    identity
                        .upgrade()
                        .is_some_and(|cached| Rc::ptr_eq(&cached, item))
                })
    }

    fn reusable(&self, items: &[Rc<CustomTabViewItem>], inputs: TabMeasureInputs) -> bool {
        self.inputs == inputs
            && self.same_items(items)
            && items.iter().zip(&self.layouts).all(|(item, layout)| {
                measured_layout(item.as_ui_element()).as_ref() == Some(layout)
            })
    }
}

/// An item's retained desired size, or `None` when it participates in layout but has no current
/// measurement. Only the item itself is read: as in WinUI, the strip's Measure depends on its
/// children's desired sizes, and an item reports its natural header width as its desired width.
fn measured_layout(element: &dyn UIElementExt) -> Option<Option<Size>> {
    if !element.participates_in_layout() {
        return Some(None);
    }
    element.measured_size().map(Some)
}
#[cfg(test)]
std::thread_local! {
    static ITEM_MEASURE_CALLS: Cell<usize> = const { Cell::new(0) };
    static INTRINSIC_WIDTH_CALLS: Cell<usize> = const { Cell::new(0) };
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
    #[prop(default = false)]
    compact: bool,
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
    last_presented_selected_index: Option<usize>,
    #[state(default = None)]
    last_presented_tab_strip_position: Option<TabStripPosition>,
    #[state(default = None)]
    last_presented_compact_tabs: Option<bool>,
    #[state(default = None)]
    last_presented_close_button_presentation: Option<CloseButtonPresentation>,
    #[state(default = Rc::new(RefCell::new(None)))]
    last_measurement_pass: Rc<RefCell<Option<MeasuredTabStripPass>>>,
    body: view! {
        on_mount {
            this.reconcile_items();
        }
        on_update(items, selected_index, tab_strip_position, compact, close_button_presentation, show_add_button, add_button_label) {
            this.sync_property_update();
            this.sync_add_button();
        }
    },
}

impl CustomTabStripPresenter {
    pub(crate) fn apply_connected_chrome(&self, connected: bool) {
        if self.connected_chrome() != connected {
            self.set_connected_chrome(connected);
            self.last_measurement_pass().borrow_mut().take();
            for item in self.items() {
                item.apply_connected_chrome(connected);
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

    fn effective_max_width(&self, available: f32, count: usize) -> f32 {
        if self.connected_chrome() {
            return Self::max_item_width(available, count, self.compact());
        }
        if count == 0 {
            return 0.0;
        }
        if self.compact() {
            available.min(GENERIC_COMPACT_MAX_WIDTH).max(0.0)
        } else if available.is_finite() {
            // Keep the current bounded strip rather than allowing offscreen headers. Whole-pixel
            // widths (native TabView rounds down too) keep header edges off fractional pixels,
            // where the selected outline's fixed edge pieces would show an antialiased seam.
            (available / count as f32).floor().clamp(0.0, 240.0)
        } else {
            240.0
        }
    }
    fn max_item_width(available_width: f32, count: usize, compact: bool) -> f32 {
        if count == 0 {
            return 0.0;
        }
        let inner_width = if available_width.is_finite() {
            (available_width - TAB_STRIP_FRAME_INSET * 2.0).max(0.0)
        } else {
            TAB_HEADER_MAX_WIDTH * count as f32
        };
        if compact {
            inner_width.min(TAB_HEADER_MAX_WIDTH)
        } else {
            (inner_width / count as f32).min(TAB_HEADER_MAX_WIDTH)
        }
    }

    /// Width a header is measured against: the canonical natural-width ceiling for compact tabs,
    /// which no strip width can raise, or the equal slot for the other tabs.
    fn measure_width(&self, max_width: f32) -> f32 {
        match (self.compact(), self.connected_chrome()) {
            (true, true) => TAB_HEADER_MAX_WIDTH,
            (true, false) => GENERIC_COMPACT_MAX_WIDTH,
            (false, _) => max_width,
        }
    }

    fn measure_inputs(&self, max_width: f32, height: f32) -> TabMeasureInputs {
        TabMeasureInputs {
            measure_width: self.measure_width(max_width),
            height,
            compact: self.compact(),
            connected: self.connected_chrome(),
            tab_strip_position: self.tab_strip_position(),
            close_button_presentation: self.close_button_presentation(),
        }
    }

    fn measured_item_width(item: &CustomTabViewItem, maximum: f32) -> f32 {
        #[cfg(test)]
        INTRINSIC_WIDTH_CALLS.with(|calls| calls.set(calls.get() + 1));
        item.measured_intrinsic_header_width(maximum).unwrap_or(0.0)
    }

    /// Strip widths for one layout: natural widths capped by the current slot, or the equal slot
    /// itself. A collapsed header (Docking hides a dragged tab) takes no strip width, so the
    /// remaining headers close up like the reference.
    fn allocated_widths(
        items: &[Rc<CustomTabViewItem>],
        natural_widths: &[f32],
        compact: bool,
        max_width: f32,
    ) -> Vec<f32> {
        items
            .iter()
            .zip(natural_widths)
            .map(|(item, natural)| {
                if item.visibility() != Visibility::Visible {
                    0.0
                } else if compact {
                    natural.min(max_width)
                } else {
                    max_width
                }
            })
            .collect()
    }

    fn fit_compact_widths(widths: &mut [f32], available_content_width: f32) {
        if !available_content_width.is_finite() {
            return;
        }
        let content_width = widths.iter().sum::<f32>();
        if content_width > available_content_width && content_width > 0.0 {
            let scale = available_content_width.max(0.0) / content_width;
            for width in widths {
                *width *= scale;
            }
        }
    }

    /// Measure phase only: measures each visible header once against `inputs` and reads its
    /// natural width from that retained measurement.
    fn measure_natural_widths(
        items: &[Rc<CustomTabViewItem>],
        inputs: TabMeasureInputs,
    ) -> Vec<f32> {
        items
            .iter()
            .map(|item| {
                if item.visibility() != Visibility::Visible {
                    return 0.0;
                }
                #[cfg(test)]
                ITEM_MEASURE_CALLS.with(|calls| calls.set(calls.get() + 1));
                item.measure(Size {
                    width: inputs.measure_width + 2.0 * item.header_overhang(),
                    height: inputs.height,
                });
                if inputs.compact {
                    Self::measured_item_width(item, inputs.measure_width)
                } else {
                    inputs.measure_width
                }
            })
            .collect()
    }

    /// Measures every visible compact header with the width Arrange will give it. As in WinUI, a
    /// parent measures a child with the constraint it arranges it in: a header squeezed below its
    /// natural width must resolve its Grid at that width, or its Star title column keeps the
    /// natural width's effective min and pushes the trailing columns (the close button) out of
    /// the header. A header that is not squeezed is measured at the natural-width ceiling again,
    /// which the Measure cache makes free when nothing changed. The pass then records the final
    /// DesiredSizes, so the next Measure can still reuse it.
    fn measure_compact_items_at_arranged_width(
        &self,
        items: &[Rc<CustomTabViewItem>],
        inputs: TabMeasureInputs,
        max_width: f32,
        available: Size,
    ) {
        let cache = self.last_measurement_pass();
        let Some(natural_widths) = cache
            .borrow()
            .as_ref()
            .map(|pass| pass.natural_widths.clone())
        else {
            return;
        };
        let mut widths = Self::allocated_widths(items, &natural_widths, true, max_width);
        Self::fit_compact_widths(
            &mut widths,
            (available.width - TAB_STRIP_FRAME_INSET * 2.0).max(0.0),
        );
        for ((item, width), natural) in items.iter().zip(&widths).zip(&natural_widths) {
            if item.visibility() != Visibility::Visible {
                continue;
            }
            let logical_width = if *width < *natural {
                *width
            } else {
                inputs.measure_width
            };
            item.measure(Size {
                width: logical_width + 2.0 * item.header_overhang(),
                height: inputs.height,
            });
        }
        if let Some(pass) = cache.borrow_mut().as_mut() {
            pass.layouts = items
                .iter()
                .map(|item| measured_layout(item.as_ui_element()).unwrap_or_default())
                .collect();
        }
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
        if items.is_empty() {
            return Some(0);
        }
        for (index, item) in items.iter().enumerate() {
            let offset = item.arranged_offset()?;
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
        if items.is_empty() {
            return (index == 0).then_some(Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height,
            });
        }
        let (x, y, item_height) = if index == items.len() {
            let item = items.last()?;
            let offset = item.arranged_offset()?;
            (
                offset.x + item.arranged_width()? - item.header_overhang(),
                offset.y,
                item.arranged_height()?,
            )
        } else {
            let item = items.get(index)?;
            let offset = item.arranged_offset()?;
            (
                offset.x + item.header_overhang(),
                offset.y,
                item.arranged_height()?,
            )
        };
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
            let compact = self.compact();
            let close = self.close_button_presentation();
            let selection_changed = self.last_presented_selected_index() != Some(selected);
            let presentation_changed = self.last_presented_tab_strip_position() != Some(position)
                || self.last_presented_compact_tabs() != Some(compact)
                || self.last_presented_close_button_presentation() != Some(close);
            if selection_changed && !presentation_changed {
                self.sync_selection_only(&items, self.last_presented_selected_index(), selected);
            } else if presentation_changed {
                self.sync_items(&items);
                // `measure_override` reads these presentation properties directly.
                self.invalidate_measure();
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
        if !unchanged {
            LayoutExt::children(self).clear();
            for item in &items {
                let visual: Rc<dyn UIElementExt> = item.clone();
                LayoutExt::children(self).add(visual);
            }
            self.set_bound_items(items.iter().map(Rc::downgrade).collect());
        }
        self.adopt_items(&items);
        self.sync_add_button();
        self.sync_items(&items);
    }

    fn sync_items(&self, items: &[Rc<CustomTabViewItem>]) {
        let selected = self.selected_index();
        let position = self.tab_strip_position();
        let compact = self.compact();
        let presentation = self.close_button_presentation();
        for (index, item) in items.iter().enumerate() {
            item.apply_connected_chrome(self.connected_chrome());
            item.set_presentation(
                index == selected,
                item.pointer_over(),
                position,
                presentation,
            );
        }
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
            }
        }
        self.set_last_presented_selected_index(Some(selected));
        self.set_last_presented_compact_tabs(Some(self.compact()));
    }
}

#[elwindui::component]
impl CustomTabStripPresenter {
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
        if items.is_empty() {
            self.last_measurement_pass().borrow_mut().take();
            return Size {
                width: TAB_STRIP_FRAME_INSET * 2.0 + reserve,
                height: TAB_STRIP_HEIGHT,
            };
        }
        let available = Size {
            width: (available.width - reserve).max(0.0),
            height: available.height,
        };
        let max_width = self.effective_max_width(available.width, visible_count(&items));
        let inputs = self.measure_inputs(max_width, available.height);
        let cache = self.last_measurement_pass();
        let reusable = cache
            .borrow()
            .as_ref()
            .is_some_and(|pass| pass.reusable(&items, inputs));
        if !reusable {
            let natural_widths = Self::measure_natural_widths(&items, inputs);
            *cache.borrow_mut() = Some(MeasuredTabStripPass {
                item_identities: items.iter().map(Rc::downgrade).collect(),
                layouts: items
                    .iter()
                    .map(|item| measured_layout(item.as_ui_element()).unwrap_or_default())
                    .collect(),
                inputs,
                natural_widths,
            });
        }
        let content_width = cache.borrow().as_ref().map_or(0.0, |pass| {
            Self::allocated_widths(&items, &pass.natural_widths, inputs.compact, max_width)
                .iter()
                .sum::<f32>()
        });
        if inputs.compact {
            self.measure_compact_items_at_arranged_width(&items, inputs, max_width, available);
        }
        Size {
            width: content_width + TAB_STRIP_FRAME_INSET * 2.0 + reserve,
            height: TAB_STRIP_HEIGHT,
        }
    }

    /// Positions the headers from the last Measure's natural widths. Arrange never measures: a
    /// header changed since then has invalidated Measure, and the next Measure refreshes it.
    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        let items = self.items();
        let reserve = self.add_button_reserve();
        let tabs_width = (final_size.width - reserve).max(0.0);
        if items.is_empty() {
            self.arrange_add_button(TAB_STRIP_FRAME_INSET, final_size.height);
            return final_size;
        }
        let compact = self.compact();
        let max_width = self.effective_max_width(tabs_width, visible_count(&items));
        let natural_widths = self
            .last_measurement_pass()
            .borrow()
            .as_ref()
            .filter(|pass| pass.same_items(&items))
            .map(|pass| pass.natural_widths.clone())
            .unwrap_or_else(|| {
                let ceiling = self.measure_width(max_width);
                items
                    .iter()
                    .map(|item| {
                        if compact {
                            item.measured_intrinsic_header_width(ceiling).unwrap_or(0.0)
                        } else {
                            max_width
                        }
                    })
                    .collect()
            });
        let mut widths = Self::allocated_widths(&items, &natural_widths, compact, max_width);
        let frame_inset = TAB_STRIP_FRAME_INSET;
        if compact {
            Self::fit_compact_widths(&mut widths, (tabs_width - frame_inset * 2.0).max(0.0));
        }
        let mut x = frame_inset;
        for (item, width) in items.iter().zip(widths) {
            let overhang = item.header_overhang();
            item.arrange(Rect {
                x: x - overhang,
                y: 0.0,
                width: width + 2.0 * overhang,
                height: final_size.height,
            });
            x += width;
        }
        self.arrange_add_button(x, final_size.height);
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
    fn compact_headers_get_a_content_width_cap_instead_of_a_shared_slot() {
        assert_eq!(
            CustomTabStripPresenter::max_item_width(200.0, 2, true),
            200.0
        );
        assert_eq!(
            CustomTabStripPresenter::max_item_width(200.0, 2, false),
            100.0
        );
        assert_eq!(
            CustomTabStripPresenter::max_item_width(640.0, 4, true),
            200.0
        );
    }

    #[test]
    fn compact_header_widths_fit_the_strip_only_when_their_sum_overflows() {
        let mut overflowing = vec![140.0, 100.0];
        CustomTabStripPresenter::fit_compact_widths(&mut overflowing, 188.0);
        assert!((overflowing[0] - 188.0 * 140.0 / 240.0).abs() < 0.001);
        assert!((overflowing[1] - 188.0 * 100.0 / 240.0).abs() < 0.001);
        assert!((overflowing.iter().sum::<f32>() - 188.0).abs() < 0.001);

        let mut fitting = vec![70.0, 50.0];
        CustomTabStripPresenter::fit_compact_widths(&mut fitting, 188.0);
        assert_eq!(fitting, vec![70.0, 50.0]);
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
        // Generic headers extend by the outline overhang on both sides of the logical width.
        assert_eq!(
            item.arranged_width(),
            Some(80.0 + 2.0 * crate::custom_tab_view_item::GENERIC_HEADER_OVERHANG)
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
            width: 452.0,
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
            // 452 / 3 rounds down to the native 150 px; edges stay on whole pixels.
            assert_eq!(
                item.arranged_offset().unwrap().x,
                index as f32 * 150.0 - overhang
            );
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
        presenter.set_compact(true);
        presenter.reconcile_items();
        ITEM_MEASURE_CALLS.with(|calls| calls.set(0));
        INTRINSIC_WIDTH_CALLS.with(|calls| calls.set(0));

        presenter.measure(Size {
            width: 200.0,
            height: TAB_STRIP_HEIGHT,
        });
        assert_eq!(ITEM_MEASURE_CALLS.with(Cell::get), 1);
        assert_eq!(INTRINSIC_WIDTH_CALLS.with(Cell::get), 1);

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
        assert_eq!(INTRINSIC_WIDTH_CALLS.with(Cell::get), 1);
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
        INTRINSIC_WIDTH_CALLS.with(|calls| calls.set(0));
    }

    fn measure_calls() -> (usize, usize) {
        (
            ITEM_MEASURE_CALLS.with(Cell::get),
            INTRINSIC_WIDTH_CALLS.with(Cell::get),
        )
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
        presenter.set_compact(true);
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
        assert_eq!(measure_calls(), (0, 0));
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

        assert_eq!(measure_calls(), (0, 0));
        assert_eq!(probe.calls(), text_calls);
        // The narrow pass still fit the strip; the last pass restored natural widths.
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
    fn strip_width_changes_reuse_natural_widths() {
        let probe = TextMeasureProbe::install();
        let (presenter, items) = connected_compact_strip(&["One", "A longer title"]);
        presenter.measure(strip(640.0));
        let text_calls = probe.calls();
        let natural: Vec<f32> = items
            .iter()
            .map(|item| item.measured_intrinsic_header_width(200.0).unwrap())
            .collect();
        reset_counters();

        // Widths at which every header keeps its natural width re-measure nothing.
        for width in [300.0, 900.0] {
            presenter.measure(strip(width));
            arrange_strip(&presenter, width);
        }
        assert_eq!(measure_calls(), (0, 0));
        assert_eq!(probe.calls(), text_calls);

        // A squeezed header is measured at the width it is arranged with (WinUI measures a child
        // with the constraint it arranges it in), but the natural widths are still reused.
        presenter.measure(strip(120.0));
        arrange_strip(&presenter, 120.0);
        assert!(probe.calls() > text_calls);
        presenter.measure(strip(900.0));
        arrange_strip(&presenter, 900.0);
        assert_eq!(measure_calls(), (0, 0));
        // The last narrow-to-wide sequence ended at 900, where natural widths fit unchanged.
        for (item, natural) in items.iter().zip(&natural) {
            assert_eq!(item.arranged_width(), Some(*natural));
        }
        presenter.measure(strip(60.0));
        arrange_strip(&presenter, 60.0);
        // Each natural width is capped by the 60 px strip, then the sum is fit proportionally.
        let capped: Vec<f32> = natural.iter().map(|width| width.min(60.0)).collect();
        let sum = capped.iter().sum::<f32>();
        for (item, capped) in items.iter().zip(&capped) {
            let fitted = item.arranged_width().unwrap();
            assert!((fitted - 60.0 * capped / sum).abs() < 0.001);
        }
        assert_eq!(measure_calls(), (0, 0));
    }

    #[test]
    fn a_squeezed_header_is_measured_with_its_arranged_width() {
        // WinUI measures a child with the constraint it arranges it in. Otherwise the header's
        // Star title column keeps the natural width's effective min and pushes the close button
        // out of the squeezed header.
        let _probe = TextMeasureProbe::install();
        let (presenter, items) =
            connected_compact_strip(&["Solution Explorer", "A substantially longer header"]);
        presenter.measure(strip(160.0));
        arrange_strip(&presenter, 160.0);
        for item in &items {
            let arranged = item.arranged_width().unwrap();
            assert!(
                arranged < 150.0,
                "the strip squeezes every header: {arranged}"
            );
            assert_eq!(item.measured_size().map(|size| size.width), Some(arranged));
        }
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
        assert_eq!(measure_calls(), (0, 0));
        presenter.measure(strip(640.0));
        assert_eq!(measure_calls(), (1, 1));
        arrange_strip(&presenter, 640.0);
        arrange_strip(&presenter, 640.0);
        assert_eq!(measure_calls(), (1, 1));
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
        assert_eq!(measure_calls(), (0, 0));
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert_eq!(item.arranged_width(), Some(inactive + 10.0));

        item.set_active_document_marker_visible(false);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert_eq!(item.arranged_width(), Some(inactive));
        assert_eq!(measure_calls(), (2, 2));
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
        assert_eq!(items[1].arranged_offset().unwrap().x, 0.0);

        items[0].set_visibility(Visibility::Visible);
        presenter.measure(strip(640.0));
        arrange_strip(&presenter, 640.0);
        assert_eq!(items[0].arranged_width(), Some(first));
        assert_eq!(items[1].arranged_offset().unwrap().x, first);
    }
}
