use super::core::base::{Point, Rect, Size};
use super::core::input::{MouseButton, PointerEventArgs};
use super::core::ui::{ControlExt, Grid, GridExt, ListExt, UIElementExt};
use super::{
    CloseButtonPresentation, CustomTabContentPresenter, CustomTabContentPresenterExt,
    CustomTabStripPresenter, CustomTabStripPresenterExt, CustomTabViewItem, CustomTabViewItemExt,
    TabCloseRequested, TabDragCompletedEventArgs, TabDragMovedEventArgs, TabDragStartedEventArgs,
    TabStripPosition, weak_self_from_visual_owner,
};
#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::collections::HashMap;
use std::rc::Rc;

const TAB_STRIP_HEIGHT: f32 = 40.0;
const TAB_DRAG_THRESHOLD: f32 = 4.0;
const CONNECTED_LEADING_RULE: f32 = 9.0;

// Children of the template's root grid.
const CLOSED_FRAME: usize = 1;
const OPEN_BACKGROUND: usize = 2;
const CONTENT_AREA: usize = 3;
const OPEN_OUTLINE: usize = 4;

fn strip_tracks(
    position: TabStripPosition,
    height: f32,
) -> Vec<elwindui::core::layout::GridLength> {
    use elwindui::core::layout::GridLength::{Fixed, Star};
    if position == TabStripPosition::Top {
        vec![Fixed(height), Star(1.0)]
    } else {
        vec![Star(1.0), Fixed(height)]
    }
}

fn header_host_tracks(
    position: TabStripPosition,
    connected: bool,
) -> Vec<elwindui::core::layout::GridLength> {
    use elwindui::core::layout::GridLength::Fixed;
    let inset = if connected { 0.0 } else { 8.0 };
    if position == TabStripPosition::Top {
        vec![Fixed(inset), Fixed(32.0)]
    } else {
        vec![Fixed(32.0), Fixed(inset)]
    }
}

#[cfg(test)]
thread_local! {
    static STRUCTURAL_RECONCILIATION_COUNTS: RefCell<HashMap<usize, usize>> =
        RefCell::new(HashMap::new());
    static PRESENTER_SEARCH_COUNTS: RefCell<HashMap<usize, usize>> =
        RefCell::new(HashMap::new());
    static PRESENTATION_APPLY_COUNTS: RefCell<HashMap<usize, usize>> =
        RefCell::new(HashMap::new());
}

#[derive(Clone, Debug)]
// This module is private; `pub` is required only so the component macro can
// name the state type in generated methods. The type remains unreachable from
// outside this crate because `custom_tab_view` is not exported.
pub enum TabGestureKind {
    Pressed,
    Dragging,
}

#[derive(Clone, Debug)]
pub struct TabGesture {
    item: std::rc::Weak<CustomTabViewItem>,
    press_position: Point,
    press_screen_position: Option<Point>,
    last_position: Point,
    last_screen_position: Option<Point>,
    kind: TabGestureKind,
}

pub enum TabItemPointerEvent {
    Pressed(PointerEventArgs),
    Moved(PointerEventArgs),
    Released(PointerEventArgs),
    Canceled(PointerEventArgs),
    Entered,
    Exited,
}

/// Inputs and image of the last drawn open frame.
type FrameImageKey = (
    (
        Size,
        TabStripPosition,
        elwindui::core::graphics::Brush,
        Option<elwindui::core::graphics::Brush>,
    ),
    elwindui::core::graphics::VectorImage,
);

/// Content frame drawn open on the strip side: the strip's baseline rule is its edge there, so its
/// corners on that side are square and the far corners keep the 4 px radius.
/// The contour is built from the arranged size while recording paint, so layout never changes.
#[elwindui::component(inherits Image)]
struct OpenContentFrame {
    #[prop(default = elwindui::core::theme::BrushStyle::Separator)]
    line: elwindui::core::theme::BrushStyle,
    // The page background the generic frame encloses; the connected frame only draws its line.
    #[prop(default = None)]
    fill: Option<elwindui::core::theme::BrushStyle>,
    #[state(default = TabStripPosition::Top)]
    open_side: TabStripPosition,
    // Tracked so a theme switch re-records the frame with the new separator colour.
    #[environment(separator)]
    separator: elwindui::core::theme::BrushStyle,
    #[state(default = Rc::new(std::cell::RefCell::new(None)))]
    image_cache: Rc<std::cell::RefCell<Option<FrameImageKey>>>,
    body: view! {
        on_update(separator, line, fill) {
            this.invalidate_render();
        }
    },
}

#[elwindui::component]
impl OpenContentFrame {
    #[overrides]
    fn measure_override(&self, _available: Size) -> Size {
        Size {
            width: 0.0,
            height: 0.0,
        }
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        final_size
    }

    #[overrides]
    fn render(&self, context: &mut elwindui::core::graphics::RenderContext<'_>) {
        use elwindui::core::theme::ResolvedValue;
        let size = Size {
            width: self.arranged_width().unwrap_or(0.0),
            height: self.arranged_height().unwrap_or(0.0),
        };
        // Resolve against this element's environment so a window-level theme applies too.
        let environment = self.effective_environment();
        let ResolvedValue::Value(line) = self.line().resolve(&environment) else {
            return;
        };
        let fill = self
            .fill()
            .and_then(|fill| match fill.resolve(&environment) {
                ResolvedValue::Value(brush) => Some(brush),
                ResolvedValue::PlatformDefault => None,
            });
        // A vector image (rebuilt only when its inputs change) keeps the backend's retained
        // surface in step with theme changes, which a reused stroke shape does not.
        let key = (size, self.open_side(), line.clone(), fill.clone());
        let cache = self.image_cache();
        let mut cache = cache.borrow_mut();
        if cache.as_ref().map(|(cached, _)| cached) != Some(&key) {
            *cache = open_frame_image(size, self.open_side(), line, fill).map(|image| (key, image));
        }
        if let Some((_, image)) = cache.as_ref() {
            context.draw_vector_image(
                image,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: size.width,
                    height: size.height,
                },
                None,
                elwindui::core::graphics::VectorImageDrawOptions {
                    fit: elwindui::core::graphics::ImageFit::Contain,
                    // As large as the page: keep shapes instead of a page-sized bitmap.
                    rasterize: elwindui::core::graphics::VectorRasterizeMode::Vector,
                    ..Default::default()
                },
            );
        }
    }
}

/// The open frame contour, and its interior when `fill` is given, as a vector image of `size`.
fn open_frame_image(
    size: Size,
    open_side: TabStripPosition,
    line: elwindui::core::graphics::Brush,
    fill: Option<elwindui::core::graphics::Brush>,
) -> Option<elwindui::core::graphics::VectorImage> {
    use elwindui::core::base::AffineTransform;
    use elwindui::core::graphics::{
        FillRule, StrokeStyle, VectorFill, VectorGroup, VectorImageBuilder, VectorNode,
        VectorPaint, VectorPaintOrder, VectorPathNode, VectorShapeRendering, VectorStroke,
    };
    let node = |path, fill, stroke| {
        VectorNode::Path(VectorPathNode {
            path,
            transform: AffineTransform::IDENTITY,
            fill,
            stroke,
            paint_order: VectorPaintOrder::default(),
            rendering: VectorShapeRendering::GeometricPrecision,
            visibility: true,
        })
    };
    let mut nodes = Vec::new();
    if let Some(fill) = fill {
        nodes.push(node(
            open_frame_path(size, open_side, 0.0)?,
            Some(VectorFill {
                paint: VectorPaint::Brush(fill),
                opacity: 1.0,
                rule: FillRule::NonZero,
            }),
            None,
        ));
    }
    nodes.push(node(
        open_frame_path(size, open_side, 0.5)?,
        None,
        Some(VectorStroke {
            paint: VectorPaint::Brush(line),
            opacity: 1.0,
            style: StrokeStyle {
                width: 1.0,
                ..StrokeStyle::default()
            },
        }),
    ));
    VectorImageBuilder::new(
        size,
        Rect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        },
    )
    .ok()?
    .root(VectorGroup {
        children: std::sync::Arc::from(nodes),
        ..VectorGroup::default()
    })
    .finish()
    .ok()
}

/// Left, far and right edges, `inset` inside `size`, of a content frame whose strip-side edge is
/// drawn by the strip. It always starts and ends on that edge.
fn open_frame_path(
    size: Size,
    open_side: TabStripPosition,
    inset: f32,
) -> Option<elwindui::core::graphics::Path> {
    use elwindui::core::graphics::PathBuilder;
    if !size.width.is_finite()
        || !size.height.is_finite()
        || size.width <= 1.0
        || size.height <= 1.0
    {
        return None;
    }
    // The line's centre keeps the 4 px radius; the outer edge follows it at a distance.
    let radius = (4.5 - inset)
        .min((size.width - 1.0) * 0.5)
        .min(size.height - 1.0);
    let (left, right, far) = (inset, size.width - inset, size.height - inset);
    let map = |x: f32, y: f32| Point {
        x,
        y: if open_side == TabStripPosition::Bottom {
            size.height - y
        } else {
            y
        },
    };
    let mut path = PathBuilder::new();
    path.move_to(map(left, 0.0))
        .line_to(map(left, far - radius))
        .quad_to(map(left, far), map(left + radius, far))
        .line_to(map(right - radius, far))
        .quad_to(map(right, far), map(right, far - radius))
        .line_to(map(right, 0.0));
    path.build().ok()
}

/// A templated tab strip and selected-content host.
#[elwindui::component(inherits Control)]
#[content(children)]
pub struct CustomTabView {
    #[environment(foreground)]
    palette_foreground: elwindui::core::theme::BrushStyle,
    #[state(default = false)]
    palette_dark: bool,
    // `crate::`-qualified: the exported shape macro names this item type in consuming crates.
    #[prop(default = Vec::new())]
    children: Vec<Rc<crate::CustomTabViewItem>>,
    #[prop(default = 0)]
    #[two_way]
    selected_index: usize,
    #[prop(default = TabStripPosition::Top)]
    tab_strip_position: TabStripPosition,
    #[prop(default = crate::TabWidthMode::Equal)]
    tab_width_mode: crate::TabWidthMode,
    #[state(default = false)]
    connected_chrome_internal: bool,
    // Docking's active group: like WinUI.Dock's `IsActive` state, every connected strip and
    // frame line takes the accent instead of the separator.
    #[state(default = false)]
    active_chrome_internal: bool,
    #[state(default = None)]
    content_header_element: Option<Rc<dyn UIElementExt>>,
    // Connected (Docking) strips start with a rule that puts the first tab's outline 13 px inside
    // the frame edge like WinUI.Dock (its 6 px rule plus the tab container margin); the generic
    // strip keeps the native TabView 8 px leading inset, matching its 8 px top inset.
    #[computed(expr = if connected_chrome_internal { CONNECTED_LEADING_RULE } else { 8.0 })]
    leading_rule_width: f32,
    #[computed(expr = header_host_tracks(tab_strip_position, connected_chrome_internal))]
    strip_host_rows: Vec<elwindui::core::layout::GridLength>,
    #[computed(expr = if tab_strip_position == TabStripPosition::Top { 1 } else { 0 })]
    strip_item_row: i32,
    #[prop(default = CloseButtonPresentation::Always)]
    close_button_presentation: CloseButtonPresentation,
    // Shows the add button after the last tab header (default hidden, Issue #334).
    #[prop(default = false)]
    show_add_button: bool,
    // Accessible name of the add button. A library has no translations of its own, so the
    // application passes its localized text (`t!(..)`); the default is English.
    #[prop(default = String::from("Add tab"))]
    add_button_label: String,
    // Add-button request. Advisory: the control never changes its list or selection.
    on_add_request: fn(),
    // Close request for a closable item, by index. Advisory: the item is never removed here.
    on_close_request: fn(usize),
    #[state(default = None)]
    add_requested_callback: Option<Rc<dyn Fn()>>,
    #[state(default = None)]
    selected_index_callback: Option<Rc<dyn Fn(usize)>>,
    #[state(default = None)]
    tab_pressed_callback: Option<Rc<dyn Fn(usize)>>,
    #[state(default = None)]
    close_requested_callback: Option<Rc<dyn Fn(usize)>>,
    #[state(default = None)]
    tab_drag_started_callback: Option<Rc<dyn Fn(TabDragStartedEventArgs)>>,
    #[state(default = None)]
    tab_drag_moved_callback: Option<Rc<dyn Fn(TabDragMovedEventArgs)>>,
    #[state(default = None)]
    tab_drag_completed_callback: Option<Rc<dyn Fn(TabDragCompletedEventArgs)>>,
    #[state(default = Vec::new())]
    bound_items: Vec<std::rc::Weak<CustomTabViewItem>>,
    #[state(default = None)]
    strip_presenter: Option<std::rc::Weak<CustomTabStripPresenter>>,
    #[state(default = None)]
    content_presenter: Option<std::rc::Weak<CustomTabContentPresenter>>,
    #[state(default = None)]
    tab_gesture: Option<TabGesture>,
    #[computed(expr = if tab_strip_position == TabStripPosition::Top { 0 } else { 1 })]
    tab_strip_row: i32,
    #[computed(expr = if tab_strip_position == TabStripPosition::Top { 1 } else { 0 })]
    content_row: i32,
    #[state(default = Vec::new())]
    template_items: Vec<Rc<CustomTabViewItem>>,
    // A lone bottom tab hides its strip unless the add button is shown (as `sync_grid_rows` does),
    // so a re-applied binding keeps it.
    #[computed(expr = strip_tracks(tab_strip_position, if tab_strip_position == TabStripPosition::Bottom && template_items.len() == 1 && !show_add_button { 0.0 } else if connected_chrome_internal { 32.0 } else { TAB_STRIP_HEIGHT }))]
    grid_rows: Vec<elwindui::core::layout::GridLength>,
    #[state(default = None)]
    last_presented_selected_index: Option<usize>,
    // The item that received a forwarded press keeps the rest of that gesture, even if the
    // presented selection changes while it is active (Docking shows a neighbour during a drag).
    #[state(default = None)]
    forwarded_gesture_item: Option<std::rc::Weak<CustomTabViewItem>>,
    #[state(default = None)]
    last_presented_tab_strip_position: Option<TabStripPosition>,
    #[state(default = None)]
    last_presented_compact_tabs: Option<crate::TabWidthMode>,
    #[state(default = None)]
    last_presented_close_button_presentation: Option<CloseButtonPresentation>,
    #[computed(expr = template_items.clone())]
    tab_items: Vec<Rc<CustomTabViewItem>>,
    #[computed(expr = template_items.clone())]
    content_items: Vec<Rc<CustomTabViewItem>>,
    #[computed(expr = elwindui::core::theme::BrushStyle::Value(
        elwindui::core::graphics::Color::TRANSPARENT.into()
    ))]
    transparent_brush: elwindui::core::theme::BrushStyle,
    #[computed(expr = if connected_chrome_internal { transparent_brush.clone() } else { super::support::native_tab_background(true, palette_dark) })]
    content_background: elwindui::core::theme::BrushStyle,
    // The selected header's fill, also laid under the page's edge to close the boundary.
    #[computed(expr = if connected_chrome_internal { elwindui::core::theme::BrushStyle::Background } else { super::support::native_tab_background(true, palette_dark) })]
    header_fill: elwindui::core::theme::BrushStyle,
    #[computed(expr = if !connected_chrome_internal { super::support::native_tab_stroke(palette_dark) } else if active_chrome_internal { super::support::accent_style() } else { elwindui::core::theme::BrushStyle::Separator })]
    frame_stroke: elwindui::core::theme::BrushStyle,
    template: template_view!(|this: Self| {
        on_mount {
            super::support::follow_platform_appearance(this.as_ref(), CustomTabView::refresh_appearance);
        }
        on_update(children, template_items, selected_index, tab_strip_position, tab_width_mode, close_button_presentation, show_add_button, add_button_label, palette_foreground) {
            this.sync_palette();
            this.reconcile_children();
        }
        let tab_strip_host = Grid {
            Grid::row: tab_strip_row
            rows: strip_host_rows
            columns: [
                elwindui::core::layout::GridLength::Fixed(leading_rule_width),
                elwindui::core::layout::GridLength::Star(1.0),
            ]
            CustomTabStripPresenter {
                Grid::row: strip_item_row
                items: tab_items
                selected_index: selected_index
                tab_strip_position: tab_strip_position
                tab_width_mode: tab_width_mode
                close_button_presentation: close_button_presentation
                show_add_button: show_add_button
                add_button_label: add_button_label
                baseline_fill: frame_stroke
                page_fill: header_fill
                leading_rule_width: leading_rule_width
                Grid::column: 1
            }
        };
        let content_presenter = CustomTabContentPresenter {
            items: content_items
            selected_index: selected_index
            Grid::row: 1
        };
        // Docking's content header sits inside the frame above the page, like WinUI.Dock's
        // `ContentOptions` inside each tab's content.
        let content_area = Grid {
            Grid::row: content_row
            rows: [
                elwindui::core::layout::GridLength::Auto,
                elwindui::core::layout::GridLength::Star(1.0),
            ]
            columns: [elwindui::core::layout::GridLength::Star(1.0)]
            Grid {
                columns: [elwindui::core::layout::GridLength::Star(1.0)]
            }
            content_presenter
        };
        let content_frame = Rectangle {
            Grid::row: content_row
            fill: content_background
            stroke: frame_stroke
            stroke_width: 1.0
            corner_radius: 4.0
            hit_test_visible: false
        };
        Grid {
            rows: grid_rows
            columns: [elwindui::core::layout::GridLength::Star(1.0)]
            tab_strip_host
            content_frame
            // The generic page background and its edges, open on the strip side.
            OpenContentFrame {
                line: frame_stroke
                fill: content_background
                hit_test_visible: false
            }
            content_area
            // Docking's edges, drawn above the page like a WinUI Border, so an opaque page cannot
            // cover them.
            OpenContentFrame {
                line: frame_stroke
                hit_test_visible: false
            }
        }
    }),
}

impl CustomTabView {
    fn sync_palette(&self) {
        let dark = super::support::native_tab_dark(self.palette_foreground());
        if self.palette_dark() != dark {
            self.set_palette_dark(dark);
        }
    }
    /// Framework integration for connected document chrome. This is not a DSL property.
    #[doc(hidden)]
    pub fn set_connected_chrome(&self, connected: bool) {
        if self.connected_chrome_internal() == connected {
            return;
        }
        // Invalidate the presentation signature, retaining item/page ownership.
        self.set_connected_chrome_internal(connected);
        self.set_last_presented_tab_strip_position(None);
        let children = self.children_values();
        for item in &children {
            item.apply_connected_chrome(connected);
        }
        let strip: Option<Rc<CustomTabStripPresenter>> =
            self.strip_presenter().and_then(|strip| strip.upgrade());
        if let Some(strip) = strip {
            strip.apply_connected_chrome(connected);
        }
        self.sync_presentation(&children);
    }

    /// Framework integration for Docking's active group: connected strip and frame lines take the
    /// accent. This is not a DSL property.
    #[doc(hidden)]
    pub fn set_active_chrome(&self, active: bool) {
        if self.active_chrome_internal() == active {
            return;
        }
        self.set_active_chrome_internal(active);
    }

    /// Whether Docking presents this view as its active group.
    #[doc(hidden)]
    pub fn active_chrome(&self) -> bool {
        self.active_chrome_internal()
    }

    /// The brush style of this view's strip and frame lines.
    #[doc(hidden)]
    pub fn frame_stroke_style(&self) -> elwindui::core::theme::BrushStyle {
        self.frame_stroke()
    }

    /// Framework integration for Docking's content header, placed inside the content frame above
    /// the page. This is not a DSL property.
    #[doc(hidden)]
    pub fn set_content_header(&self, header: Option<Rc<dyn UIElementExt>>) {
        self.set_content_header_element(header);
        self.place_content_header();
    }

    fn place_content_header(&self) {
        let header = self.content_header_element();
        let Some(root) = self.__template_root() else {
            return;
        };
        let Some(area) = root.visual_children().get(CONTENT_AREA).cloned() else {
            return;
        };
        let Some(host) = area.visual_children().first().cloned() else {
            return;
        };
        let Some(host) = host.as_any().downcast_ref::<Grid>() else {
            return;
        };
        let current = host.visual_children().first().cloned();
        let unchanged = match (&current, &header) {
            (Some(current), Some(header)) => Rc::ptr_eq(current, header),
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            super::core::ui::LayoutExt::children(host).clear();
            if let Some(header) = header {
                super::core::ui::LayoutExt::children(host).add(header);
            }
        }
    }
}

#[elwindui::component]
impl CustomTabView {
    #[overrides]
    fn accessibility_intrinsic_semantics(
        &self,
    ) -> Option<super::core::accessibility::AccessibilitySemantics> {
        use super::core::accessibility::{AccessibilityRole, AccessibilitySemantics};
        Some(AccessibilitySemantics::new(AccessibilityRole::TabList))
    }

    #[overrides]
    fn on_apply_template(&self) {
        self.sync_palette();
        self.set_clip_to_bounds(Some(true));
        // The strip's page joint reaches one pixel into the content row.
        if let Some(host) = self
            .__template_root()
            .and_then(|root| root.visual_children().first().cloned())
        {
            host.set_clip_to_bounds(Some(false));
        }
        self.cache_presenters();
        self.reconcile_children();
        self.place_content_header();
    }
}

/// A templated splitter that reports logical-axis drag deltas.

impl CustomTabView {
    fn strip_offset(&self, strip: &Rc<CustomTabStripPresenter>) -> Option<Point> {
        let mut node: Rc<dyn UIElementExt> = strip.clone();
        let mut offset = Point { x: 0.0, y: 0.0 };
        for _ in 0..32 {
            if node
                .as_any()
                .downcast_ref::<Self>()
                .is_some_and(|view| std::ptr::eq(view, self))
            {
                return Some(offset);
            }
            let local = node.arranged_offset()?;
            offset.x += local.x;
            offset.y += local.y;
            node = node.visual_parent()?;
        }
        None
    }

    /// Resolves a group-local point against the retained tab-strip header geometry.
    #[doc(hidden)]
    pub fn tab_insertion_index_at(&self, point: Point) -> Option<usize> {
        let (strip, _) = self.presenters();
        let strip = strip?;
        let offset = self.strip_offset(&strip)?;
        strip.tab_insertion_index_at(Point {
            x: point.x - offset.x,
            y: point.y - offset.y,
        })
    }

    /// Returns an insertion boundary in this tab view's local coordinates.
    #[doc(hidden)]
    pub fn tab_insertion_boundary(&self, index: usize) -> Option<Rect> {
        let (strip, _) = self.presenters();
        let strip = strip?;
        let offset = self.strip_offset(&strip)?;
        let boundary = strip.tab_insertion_boundary(index)?;
        Some(Rect {
            x: offset.x + boundary.x,
            y: offset.y + boundary.y,
            width: boundary.width,
            height: boundary.height,
        })
    }

    /// Returns a newly constructed tab view.
    pub fn new_view() -> Rc<Self> {
        Self::new()
    }

    /// Compatibility alias for the original short tab-position property name.
    pub fn tab_position(&self) -> TabStripPosition {
        self.tab_strip_position()
    }

    /// Compatibility alias for the original short tab-position property setter.
    pub fn set_tab_position(&self, position: TabStripPosition) {
        self.set_tab_strip_position(position);
    }

    /// Replaces the ordered tab list and reconciles its logical and visual ownership.
    pub fn replace_children(&self, children: Vec<Rc<CustomTabViewItem>>) {
        self.set_children_internal(children);
    }

    /// Returns the established typed ordered-list surface for tab items.
    #[cfg(not(rust_analyzer))]
    pub fn children(&self) -> &dyn ListExt<dyn CustomTabViewItemExt> {
        self
    }

    /// Replaces the concrete list used by declarative and programmatic callers.
    #[cfg(not(rust_analyzer))]
    pub fn set_children(&self, children: Vec<Rc<CustomTabViewItem>>) {
        self.set_children_internal(children);
    }

    fn set_children_internal(&self, children: Vec<Rc<CustomTabViewItem>>) {
        #[cfg(rust_analyzer)]
        self.set_children(children);
        #[cfg(not(rust_analyzer))]
        <Self as CustomTabViewExt>::set_children(self, children);
    }

    /// Appends one item to the ordered tab list.
    pub fn append_child(&self, item: Rc<CustomTabViewItem>) {
        let mut children = self.children_values();
        children.push(item);
        self.set_children_internal(children);
    }

    /// Removes and returns an item by index, if present.
    pub fn remove_child(&self, index: usize) -> Option<Rc<CustomTabViewItem>> {
        let mut children = self.children_values();
        if index >= children.len() {
            return None;
        }
        let removed = children.remove(index);
        self.set_children_internal(children);
        Some(removed)
    }

    /// Selects a child and emits the TwoWay notification when the value changes.
    pub fn select_index(&self, index: usize) -> bool {
        if index >= self.children_values().len() || self.selected_index() == index {
            return false;
        }
        self.set_selected_index(index);
        if let Some(callback) = self.selected_index_callback() {
            callback(index);
        }
        true
    }

    /// Registers the callback used by user-driven TwoWay selected-index changes.
    pub fn set_on_selected_index_change(&self, callback: Box<dyn Fn(usize)>) {
        self.set_selected_index_callback(Some(Rc::new(callback)));
    }

    /// Registers the callback used by user-driven TwoWay selected-index changes.
    pub fn set_on_selected_index_changed(&self, callback: impl Fn(usize) + 'static) {
        self.set_on_selected_index_change(Box::new(callback));
    }

    /// Docking integration: called for every left press on a header, including a press on the
    /// header that is already selected (which emits no selection change). Docking activates the
    /// pressed Document on it, as the WinUI.Dock reference does on tab pointer press.
    #[doc(hidden)]
    pub fn set_on_tab_pressed(&self, callback: Option<Box<dyn Fn(usize)>>) {
        self.set_tab_pressed_callback(callback.map(Rc::from));
    }

    /// Removes the selected-index callback.
    pub fn clear_on_selected_index_changed(&self) {
        self.set_selected_index_callback(None);
    }

    /// Registers a close-request callback. A request never removes an item itself.
    pub fn set_on_close_request(&self, callback: Box<dyn Fn(usize)>) {
        self.set_close_requested_callback(Some(Rc::new(callback)));
    }

    /// Registers a close-request callback using the payload alias retained for compatibility.
    pub fn set_on_close_requested(&self, callback: impl Fn(TabCloseRequested) + 'static) {
        self.set_on_close_request(Box::new(move |index| callback(TabCloseRequested { index })));
    }

    /// Registers the add-button request callback. A request never adds an item or changes the
    /// selection; the application decides what, if anything, to add.
    pub fn set_on_add_request(&self, callback: Box<dyn Fn()>) {
        self.set_add_requested_callback(Some(Rc::from(callback)));
    }

    /// Returns the add affordance while `show_add_button` shows it (mounted template only).
    pub fn add_button(&self) -> Option<Rc<dyn UIElementExt>> {
        let (strip, _) = self.presenters();
        strip
            .and_then(|strip| strip.shown_add_button())
            .map(|button| button as Rc<dyn UIElementExt>)
    }

    /// Requests closure of a tab if its capability permits user closure.
    pub fn request_close(&self, index: usize) -> bool {
        let children = self.children_values();
        let Some(item) = children.get(index) else {
            return false;
        };
        if !item.is_closable() {
            return false;
        }
        if let Some(callback) = self.close_requested_callback() {
            callback(index);
        }
        true
    }

    /// Sets the tab-drag-started callback.
    pub fn set_on_tab_drag_started(&self, callback: Box<dyn Fn(TabDragStartedEventArgs)>) {
        self.set_tab_drag_started_callback(Some(Rc::from(callback)));
    }

    /// Sets the tab-drag-moved callback.
    pub fn set_on_tab_drag_moved(&self, callback: Box<dyn Fn(TabDragMovedEventArgs)>) {
        self.set_tab_drag_moved_callback(Some(Rc::from(callback)));
    }

    /// Sets the tab-drag-completed callback.
    pub fn set_on_tab_drag_completed(&self, callback: Box<dyn Fn(TabDragCompletedEventArgs)>) {
        self.set_tab_drag_completed_callback(Some(Rc::from(callback)));
    }

    /// Forwards a pointer event from another part of this document's presentation through the
    /// same selection, threshold, and drag callbacks used by its tab header.
    #[doc(hidden)]
    pub fn forward_item_pointer_event(&self, index: usize, event: TabItemPointerEvent) {
        let Some(item) = self.children_values().get(index).cloned() else {
            return;
        };
        self.handle_item_pointer(&item, event);
    }

    /// Forwards a pointer event from a selected-document surface through its tab header gesture.
    #[doc(hidden)]
    pub fn forward_selected_item_pointer_event(&self, event: TabItemPointerEvent) {
        if let TabItemPointerEvent::Pressed(args) | TabItemPointerEvent::Released(args) = &event
            && args.button != Some(MouseButton::Left)
        {
            // Another button neither starts nor ends a forwarded gesture.
            return;
        }
        if matches!(event, TabItemPointerEvent::Pressed(_)) {
            // A drag still running shows another item in place of the one it took; end it first.
            self.cancel_tab_gesture();
        }
        let item = match self.forwarded_gesture_item() {
            // The gesture belongs to the item it began on, also after that moved or left.
            Some(item) if !matches!(event, TabItemPointerEvent::Pressed(_)) => item.upgrade(),
            _ => self.children_values().get(self.selected_index()).cloned(),
        };
        match &event {
            TabItemPointerEvent::Pressed(_) => {
                self.set_forwarded_gesture_item(item.as_ref().map(Rc::downgrade));
            }
            TabItemPointerEvent::Released(_) | TabItemPointerEvent::Canceled(_) => {
                self.set_forwarded_gesture_item(None);
            }
            _ => {}
        }
        if let Some(item) = item.filter(|item| self.index_of(item).is_some()) {
            self.handle_item_pointer(&item, event);
        }
    }

    /// Appearance-only refresh after the effective platform appearance changed (Issue #370).
    /// Separate from [`Self::refresh_theme`]: only parts whose foreground resolves to the platform
    /// default react, in place. Selection, content, items and glyph elements keep their identity,
    /// and measure is never invalidated; text drawn in the default foreground is repainted.
    pub(crate) fn refresh_appearance(&self) {
        let mut follows = false;
        if super::support::follows_platform_appearance(self.palette_foreground()) {
            self.sync_palette();
            follows = true;
        }
        for item in &self.children_values() {
            follows |= item.refresh_appearance();
        }
        if let Some(button) = self.add_button()
            && let Some(button) = button
                .as_any()
                .downcast_ref::<super::CustomTabCloseButton>()
        {
            follows |= button.refresh_appearance();
        }
        if !follows {
            return;
        }
        #[cfg(test)]
        APPEARANCE_REFRESH_COUNT.with(|count| count.set(count.get() + 1));
        self.invalidate_render();
    }

    /// Reapplies runtime-owned tab chrome that is resolved from the application theme.
    pub fn refresh_theme(&self) {
        // The view's own palette (content background, frame) and the add button follow the same
        // re-evaluation as the items: the platform appearance may have changed while the
        // foreground stayed the platform default (Issue #347).
        self.sync_palette();
        let children = self.children_values();
        for item in &children {
            item.refresh_theme();
        }
        let strip: Option<Rc<CustomTabStripPresenter>> = self
            .strip_presenter()
            .and_then(|presenter| presenter.upgrade());
        if let Some(strip) = strip {
            strip.refresh_theme();
        }
        // Theme changes can refresh a template before the next normal property pass. Reapply the
        // retained selection presentation immediately so the visible header/content pair cannot
        // fall back to index zero while the DockLayoutModel still names another active item.
        self.sync_presentation(&children);
        // Explicitly typed (issue #239): rust-analyzer, unlike rustc, cannot infer `presenter`'s
        // type from an inline `if let Some(presenter) = ... .and_then(...) { presenter.method(...) }`
        // here the way the return-type-anchored `presenters()` above does.
        let presenter: Option<Rc<CustomTabContentPresenter>> = self
            .content_presenter()
            .and_then(|presenter| presenter.upgrade());
        if let Some(presenter) = presenter {
            presenter.refresh_presentation();
        }
        if let Some(root) = self.__template_root()
            && let Some(frame) = root.visual_children().get(OPEN_OUTLINE)
        {
            frame.invalidate_render();
        }
        self.invalidate_measure();
    }

    fn children_values(&self) -> Vec<Rc<CustomTabViewItem>> {
        #[cfg(rust_analyzer)]
        {
            self.children()
        }
        #[cfg(not(rust_analyzer))]
        {
            <Self as CustomTabViewExt>::children(self)
        }
    }

    /// Returns the typed ordered-list surface used by dynamic content composition.
    pub fn children_list(&self) -> &dyn ListExt<dyn CustomTabViewItemExt> {
        self
    }

    fn reconcile_children(&self) {
        let children = self.children_values();
        let unchanged = self.bound_items().len() == children.len()
            && self
                .bound_items()
                .iter()
                .zip(children.iter())
                .all(|(old, new)| {
                    let old: Option<Rc<CustomTabViewItem>> = old.upgrade();
                    old.is_some_and(|old| Rc::ptr_eq(&old, new))
                });
        if unchanged {
            self.sync_presentation(&children);
            return;
        }

        self.validate_children(&children);
        if self.cancel_removed_gesture(&children) {
            self.reconcile_children();
            return;
        }
        #[cfg(test)]
        self.note_structural_reconciliation();

        let old_items: Vec<Rc<CustomTabViewItem>> = self
            .bound_items()
            .into_iter()
            .filter_map(|item: std::rc::Weak<CustomTabViewItem>| item.upgrade())
            .collect();
        for old in old_items {
            old.set_owner_pointer_handler(None);
            old.set_owner_close_handler(None);
            old.set_owner_activate_handler(None);
        }

        let weak_view: std::rc::Weak<CustomTabView> = self.weak_self();
        for item in &children {
            let weak_item: std::rc::Weak<CustomTabViewItem> = Rc::downgrade(item);
            let weak_view_for_activate = weak_view.clone();
            // An accessibility Activate on a tab selects it through the same user-selection path
            // as a header press, so `on_selected_index_change` is notified once (Issue #359).
            item.set_owner_activate_handler(Some(Box::new(move || {
                let view: Option<Rc<CustomTabView>> = weak_view_for_activate.upgrade();
                let item: Option<Rc<CustomTabViewItem>> = weak_item.upgrade();
                if let (Some(view), Some(item)) = (view, item) {
                    if let Some(index) = view.index_of(&item) {
                        let _ = view.select_index(index);
                    }
                }
            })));
            let weak_item: std::rc::Weak<CustomTabViewItem> = Rc::downgrade(item);
            let weak_view_for_pointer = weak_view.clone();
            item.set_owner_pointer_handler(Some(Box::new(move |event| {
                let view: Option<Rc<CustomTabView>> = weak_view_for_pointer.upgrade();
                let item: Option<Rc<CustomTabViewItem>> = weak_item.upgrade();
                if let (Some(view), Some(item)) = (view, item) {
                    view.handle_item_pointer(&item, event);
                }
            })));
            let weak_item: std::rc::Weak<CustomTabViewItem> = Rc::downgrade(item);
            let weak_view_for_close = weak_view.clone();
            item.set_owner_close_handler(Some(Box::new(move || {
                let view: Option<Rc<CustomTabView>> = weak_view_for_close.upgrade();
                let item: Option<Rc<CustomTabViewItem>> = weak_item.upgrade();
                if let (Some(view), Some(item)) = (view, item) {
                    if let Some(index) = view.index_of(&item) {
                        view.request_close(index);
                    }
                }
            })));
        }

        self.set_bound_items(
            children
                .iter()
                .map(|item: &Rc<CustomTabViewItem>| Rc::downgrade(item))
                .collect(),
        );
        let template_matches = self.template_items().len() == children.len()
            && self
                .template_items()
                .iter()
                .zip(children.iter())
                .all(|(old, new)| Rc::ptr_eq(old, new));
        if !template_matches {
            self.set_template_items(children.clone());
            self.sync_presenters_structural(&children);
            return;
        }
        self.sync_presenters_structural(&children);
    }

    fn cache_presenters(&self) {
        #[cfg(test)]
        self.note_presenter_search();
        let strip = super::core::visual_tree::find_all::<CustomTabStripPresenter>(self)
            .into_iter()
            .find_map(|node| {
                node.as_any()
                    .is::<CustomTabStripPresenter>()
                    .then(|| Rc::downgrade(&concrete_element::<CustomTabStripPresenter>(node)))
            });
        let content = super::core::visual_tree::find_all::<CustomTabContentPresenter>(self)
            .into_iter()
            .find_map(|node| {
                node.as_any()
                    .is::<CustomTabContentPresenter>()
                    .then(|| Rc::downgrade(&concrete_element::<CustomTabContentPresenter>(node)))
            });
        let strip_presenter: Option<Rc<CustomTabStripPresenter>> =
            strip.as_ref().and_then(|presenter| presenter.upgrade());
        if let Some(presenter) = strip_presenter {
            let owner: std::rc::Weak<dyn UIElementExt> = self.weak_self();
            presenter.set_add_button_semantic_owner(owner);
            let weak_view: std::rc::Weak<CustomTabView> = self.weak_self();
            presenter.set_on_add(Some(Rc::new(move || {
                let view: Option<Rc<CustomTabView>> = weak_view.upgrade();
                if let Some(callback) = view.and_then(|view| view.add_requested_callback()) {
                    callback();
                }
            })));
        }
        self.set_strip_presenter(strip);
        self.set_content_presenter(content);
    }

    fn presenters(
        &self,
    ) -> (
        Option<Rc<CustomTabStripPresenter>>,
        Option<Rc<CustomTabContentPresenter>>,
    ) {
        let strip = self
            .strip_presenter()
            .and_then(|presenter| presenter.upgrade());
        let content = self
            .content_presenter()
            .and_then(|presenter| presenter.upgrade());
        if strip.is_none() || content.is_none() {
            self.cache_presenters();
            return (
                self.strip_presenter()
                    .and_then(|presenter| presenter.upgrade()),
                self.content_presenter()
                    .and_then(|presenter| presenter.upgrade()),
            );
        }
        (strip, content)
    }

    fn sync_presenters_structural(&self, children: &[Rc<CustomTabViewItem>]) {
        let selected = self.selected_index();
        let position = self.tab_strip_position();
        let compact = self.tab_width_mode();
        let close = self.close_button_presentation();

        self.sync_grid_rows();
        let (strip_presenter, content_presenter) = self.presenters();
        if let Some(presenter) = strip_presenter {
            presenter.apply_connected_chrome(self.connected_chrome_internal());
            presenter.set_items(children.to_vec());
            presenter.set_selected_index(selected);
            presenter.set_tab_strip_position(position);
            presenter.set_tab_width_mode(compact);
            presenter.set_close_button_presentation(close);
            presenter
                .as_ui_element()
                .set_attached::<i32>("Grid", "row", self.strip_item_row());
            presenter.reconcile_items();
        }
        if let Some(presenter) = content_presenter {
            presenter.set_items(children.to_vec());
            presenter.set_selected_index(selected);
            // The page row of the content area, below the optional content header.
            presenter
                .as_ui_element()
                .set_attached::<i32>("Grid", "row", 1);
            presenter.reconcile_contents();
        }
        for (index, item) in children.iter().enumerate() {
            item.apply_connected_chrome(self.connected_chrome_internal());
            item.set_presentation(index == selected, item.pointer_over(), position, close);
        }
        self.set_last_presented_selected_index(Some(selected));
        self.set_last_presented_tab_strip_position(Some(position));
        self.set_last_presented_compact_tabs(Some(compact));
        self.set_last_presented_close_button_presentation(Some(close));
    }

    fn sync_presentation(&self, children: &[Rc<CustomTabViewItem>]) {
        let selected = self.selected_index();
        let position = self.tab_strip_position();
        let compact = self.tab_width_mode();
        let close = self.close_button_presentation();
        let previous = self.last_presented_selected_index();
        let presentation_unchanged = previous == Some(selected)
            && self.last_presented_tab_strip_position() == Some(position)
            && self.last_presented_compact_tabs() == Some(compact)
            && self.last_presented_close_button_presentation() == Some(close);
        if presentation_unchanged {
            // The strip row and frame also follow the item count (a lone bottom tab hides its
            // strip), which this signature does not cover; the sync writes only changed values.
            self.sync_grid_rows();
            return;
        }
        #[cfg(test)]
        self.note_presentation_apply();

        self.sync_grid_rows();
        let (strip_presenter, content_presenter) = self.presenters();
        let selection_only = self.last_presented_tab_strip_position() == Some(position)
            && self.last_presented_compact_tabs() == Some(compact)
            && self.last_presented_close_button_presentation() == Some(close)
            && previous != Some(selected);
        if selection_only {
            if let Some(presenter) = strip_presenter.as_ref() {
                presenter.set_selected_index(selected);
            }
            if let Some(presenter) = content_presenter.as_ref() {
                presenter.set_selected_index(selected);
            }
        } else {
            if let Some(presenter) = strip_presenter.as_ref() {
                presenter.set_selected_index(selected);
                presenter.set_tab_strip_position(position);
                presenter.set_tab_width_mode(compact);
                presenter.set_close_button_presentation(close);
                presenter
                    .as_ui_element()
                    .set_attached::<i32>("Grid", "row", self.strip_item_row());
            }
            if let Some(presenter) = content_presenter.as_ref() {
                presenter.set_selected_index(selected);
                presenter
                    .as_ui_element()
                    .set_attached::<i32>("Grid", "row", 1);
            }
        }
        if strip_presenter.is_none() {
            if selection_only {
                for index in [previous, Some(selected)].into_iter().flatten() {
                    if let Some(item) = children.get(index) {
                        item.set_presentation(
                            index == selected,
                            item.pointer_over(),
                            position,
                            close,
                        );
                    }
                }
            } else {
                for (index, item) in children.iter().enumerate() {
                    item.set_presentation(index == selected, item.pointer_over(), position, close);
                }
            }
        }
        self.set_last_presented_selected_index(Some(selected));
        self.set_last_presented_tab_strip_position(Some(position));
        self.set_last_presented_compact_tabs(Some(compact));
        self.set_last_presented_close_button_presentation(Some(close));
    }

    #[cfg(test)]
    fn note_presentation_apply(&self) {
        let key = self as *const Self as usize;
        PRESENTATION_APPLY_COUNTS.with(|counts| {
            *counts.borrow_mut().entry(key).or_default() += 1;
        });
    }

    #[cfg(test)]
    pub(crate) fn presentation_apply_count_for_test(&self) -> usize {
        let key = self as *const Self as usize;
        PRESENTATION_APPLY_COUNTS.with(|counts| counts.borrow().get(&key).copied().unwrap_or(0))
    }

    fn sync_grid_rows(&self) {
        let Some(root) = self.__template_root() else {
            return;
        };
        let Some(grid) = root.as_any().downcast_ref::<Grid>() else {
            return;
        };
        let strip_height = if self.connected_chrome_internal() {
            32.0
        } else {
            TAB_STRIP_HEIGHT
        };
        let rows = if self.tab_strip_position() == TabStripPosition::Top {
            vec![
                elwindui::core::layout::GridLength::Fixed(strip_height),
                elwindui::core::layout::GridLength::Star(1.0),
            ]
        } else if self.children_values().len() == 1 && !self.show_add_button() {
            vec![
                elwindui::core::layout::GridLength::Star(1.0),
                elwindui::core::layout::GridLength::Fixed(0.0),
            ]
        } else {
            vec![
                elwindui::core::layout::GridLength::Star(1.0),
                elwindui::core::layout::GridLength::Fixed(strip_height),
            ]
        };
        grid.set_rows(rows);
        let strip_visibility = if self.tab_strip_position() == TabStripPosition::Bottom
            && self.children_values().len() == 1
            && !self.show_add_button()
        {
            elwindui::core::layout::Visibility::Collapsed
        } else {
            elwindui::core::layout::Visibility::Visible
        };
        self.sync_content_frame(
            strip_visibility == elwindui::core::layout::Visibility::Visible,
            grid,
        );
        let strip: Option<Rc<CustomTabStripPresenter>> = self
            .strip_presenter()
            .and_then(|presenter| presenter.upgrade());
        if let Some(strip) = strip {
            strip.set_visibility(strip_visibility);
        }
    }

    /// A visible strip supplies the frame's strip-side edge, like WinUI.Dock's
    /// `BorderThickness="1,0,1,1"` content border: its baseline rule continues into square frame
    /// corners and only the selected tab opens it. The generic frame also paints the page
    /// background behind the page. Without a visible strip the content keeps its closed rounded
    /// frame.
    fn sync_content_frame(&self, strip_visible: bool, grid: &Grid) {
        let children = grid.visual_children();
        let connected = self.connected_chrome_internal();
        let content_row = if self.tab_strip_position() == TabStripPosition::Top {
            1
        } else {
            0
        };
        for (index, shown) in [
            (CLOSED_FRAME, !strip_visible),
            (OPEN_BACKGROUND, strip_visible && !connected),
            (OPEN_OUTLINE, strip_visible && connected),
        ] {
            let Some(frame) = children.get(index) else {
                return;
            };
            frame.set_visibility(if shown {
                elwindui::core::layout::Visibility::Visible
            } else {
                elwindui::core::layout::Visibility::Collapsed
            });
            if let Some(open) = frame.as_any().downcast_ref::<OpenContentFrame>() {
                open.as_ui_element()
                    .set_attached_if_changed("Grid", "row", content_row);
                if open.open_side() != self.tab_strip_position() {
                    open.set_open_side(self.tab_strip_position());
                    frame.invalidate_render();
                }
            }
        }
        if let Some(area) = children.get(CONTENT_AREA) {
            area.as_ui_element()
                .set_attached_if_changed("Grid", "row", content_row);
        }
    }

    fn validate_children(&self, children: &[Rc<CustomTabViewItem>]) {
        let owner = self
            .strip_presenter()
            .and_then(|presenter| presenter.upgrade())
            .or_else(|| {
                self.cache_presenters();
                self.strip_presenter()
                    .and_then(|presenter| presenter.upgrade())
            });
        for (index, child) in children.iter().enumerate() {
            assert!(
                !children[..index]
                    .iter()
                    .any(|previous| Rc::ptr_eq(previous, child)),
                "CustomTabView cannot attach the same CustomTabViewItem twice; detach the duplicate first"
            );
            if let Some(parent) = child.visual_parent() {
                assert!(
                    owner
                        .as_ref()
                        .is_some_and(|owner: &Rc<CustomTabStripPresenter>| {
                            // Headers live in the strip's private clipping viewport.
                            parent
                                .as_any()
                                .downcast_ref::<crate::custom_tab_strip_presenter::TabStripViewport>()
                                .is_some_and(|viewport| viewport.is_owned_by(owner))
                        }),
                    "CustomTabViewItem is already owned by another Visual parent; detach it before attaching"
                );
            }
        }
    }

    fn cancel_removed_gesture(&self, children: &[Rc<CustomTabViewItem>]) -> bool {
        let Some(gesture) = self.tab_gesture() else {
            return false;
        };
        let gesture_item: Option<Rc<CustomTabViewItem>> = gesture.item.upgrade();
        let still_present = gesture_item.is_some_and(|item| {
            children
                .iter()
                .any(|candidate| Rc::ptr_eq(candidate, &item))
        });
        if still_present {
            return false;
        }
        self.set_tab_gesture(None);
        if matches!(gesture.kind, TabGestureKind::Dragging) {
            if let Some(callback) = self.tab_drag_completed_callback() {
                callback(TabDragCompletedEventArgs {
                    index: gesture_index(&gesture, self),
                    position: gesture.last_position,
                    screen_position: gesture.last_screen_position,
                    canceled: true,
                });
                return true;
            }
        }
        false
    }

    fn handle_item_pointer(&self, item: &Rc<CustomTabViewItem>, event: TabItemPointerEvent) {
        match event {
            TabItemPointerEvent::Pressed(event) => self.handle_pointer_pressed(item, &event),
            TabItemPointerEvent::Moved(event) => self.handle_pointer_moved(item, &event),
            TabItemPointerEvent::Released(event) => self.handle_pointer_released(item, &event),
            TabItemPointerEvent::Canceled(event) => self.handle_pointer_canceled(item, &event),
            TabItemPointerEvent::Entered => item.update_pointer_over(true),
            TabItemPointerEvent::Exited => item.update_pointer_over(false),
        }
    }

    fn handle_pointer_pressed(&self, item: &Rc<CustomTabViewItem>, event: &PointerEventArgs) {
        if event.button != Some(MouseButton::Left) {
            return;
        }
        // The release of the last gesture never came, or another finger went down.
        self.cancel_tab_gesture();
        self.set_tab_gesture(Some(TabGesture {
            item: Rc::downgrade(item),
            press_position: event.position,
            press_screen_position: event.screen_position,
            last_position: event.position,
            last_screen_position: event.screen_position,
            kind: TabGestureKind::Pressed,
        }));
        if let Some(index) = self.index_of(item) {
            let _ = self.select_index(index);
            if let Some(callback) = self.tab_pressed_callback() {
                callback(index);
            }
        }
    }

    fn handle_pointer_moved(&self, item: &Rc<CustomTabViewItem>, event: &PointerEventArgs) {
        let Some(mut gesture) = self.tab_gesture() else {
            return;
        };
        if !gesture
            .item
            .upgrade()
            .is_some_and(|active| Rc::ptr_eq(&active, item))
        {
            return;
        }
        gesture.last_position = event.position;
        gesture.last_screen_position = event.screen_position;
        match gesture.kind.clone() {
            TabGestureKind::Pressed => {
                let dx = event.position.x - gesture.press_position.x;
                let dy = event.position.y - gesture.press_position.y;
                if dx.mul_add(dx, dy * dy).sqrt() < TAB_DRAG_THRESHOLD {
                    self.set_tab_gesture(Some(gesture));
                    return;
                }
                gesture.kind = TabGestureKind::Dragging;
                self.set_tab_gesture(Some(gesture.clone()));
                let gesture_item = gesture.item.clone();
                let Some(index) = self.item_index_from_weak(&gesture_item) else {
                    return;
                };
                if let Some(callback) = self.tab_drag_started_callback() {
                    callback(TabDragStartedEventArgs {
                        index,
                        position: gesture.press_position,
                        screen_position: gesture.press_screen_position,
                    });
                }

                let Some(current) = self.tab_gesture() else {
                    return;
                };
                let current_item: Option<Rc<CustomTabViewItem>> = current.item.upgrade();
                let original_item: Option<Rc<CustomTabViewItem>> = gesture_item.upgrade();
                let same_item = current_item
                    .zip(original_item)
                    .is_some_and(|(current, original)| Rc::ptr_eq(&current, &original));
                if !same_item || !matches!(current.kind, TabGestureKind::Dragging) {
                    return;
                }
                let Some(index) = self.item_index_from_weak(&current.item) else {
                    return;
                };
                if let Some(callback) = self.tab_drag_moved_callback() {
                    callback(TabDragMovedEventArgs {
                        index,
                        position: event.position,
                        screen_position: event.screen_position,
                    });
                }
            }
            TabGestureKind::Dragging => {
                self.set_tab_gesture(Some(gesture.clone()));
                if let Some(index) = self.item_index_from_weak(&gesture.item) {
                    if let Some(callback) = self.tab_drag_moved_callback() {
                        callback(TabDragMovedEventArgs {
                            index,
                            position: event.position,
                            screen_position: event.screen_position,
                        });
                    }
                }
            }
        }
    }

    fn handle_pointer_released(&self, item: &Rc<CustomTabViewItem>, event: &PointerEventArgs) {
        if event.button != Some(MouseButton::Left) {
            return;
        }
        let Some(gesture) = self.tab_gesture() else {
            return;
        };
        if !gesture
            .item
            .upgrade()
            .is_some_and(|active| Rc::ptr_eq(&active, item))
        {
            return;
        }
        self.set_tab_gesture(None);
        if matches!(gesture.kind, TabGestureKind::Dragging) {
            let index = gesture_index(&gesture, self);
            if let Some(callback) = self.tab_drag_completed_callback() {
                callback(TabDragCompletedEventArgs {
                    index,
                    position: event.position,
                    screen_position: event.screen_position,
                    canceled: false,
                });
            }
        }
    }

    fn handle_pointer_canceled(&self, item: &Rc<CustomTabViewItem>, event: &PointerEventArgs) {
        let Some(gesture) = self.tab_gesture() else {
            return;
        };
        if !gesture
            .item
            .upgrade()
            .is_some_and(|active| Rc::ptr_eq(&active, item))
        {
            return;
        }
        self.cancel_tab_gesture();
        let _ = event;
    }

    fn cancel_tab_gesture(&self) {
        let Some(gesture) = self.tab_gesture() else {
            return;
        };
        self.set_tab_gesture(None);
        if matches!(gesture.kind, TabGestureKind::Dragging) {
            if let Some(callback) = self.tab_drag_completed_callback() {
                callback(TabDragCompletedEventArgs {
                    index: gesture_index(&gesture, self),
                    position: gesture.last_position,
                    screen_position: gesture.last_screen_position,
                    canceled: true,
                });
            }
        }
    }

    fn index_of(&self, item: &CustomTabViewItem) -> Option<usize> {
        self.children_values()
            .iter()
            .position(|candidate| std::ptr::eq(candidate.as_ref(), item))
    }

    fn item_index_from_weak(&self, item: &std::rc::Weak<CustomTabViewItem>) -> Option<usize> {
        item.upgrade().and_then(|item| self.index_of(&item))
    }

    fn weak_self(&self) -> std::rc::Weak<Self> {
        weak_self_from_visual_owner(self)
    }

    #[cfg(test)]
    fn note_structural_reconciliation(&self) {
        let key = self as *const Self as usize;
        STRUCTURAL_RECONCILIATION_COUNTS.with(|counts| {
            let mut counts = counts.borrow_mut();
            *counts.entry(key).or_default() += 1;
        });
    }

    #[cfg(test)]
    pub(crate) fn structural_reconciliation_count_for_test(&self) -> usize {
        let key = self as *const Self as usize;
        STRUCTURAL_RECONCILIATION_COUNTS
            .with(|counts| counts.borrow().get(&key).copied().unwrap_or(0))
    }

    #[cfg(test)]
    pub(crate) fn presenter_search_count_for_test(&self) -> usize {
        let key = self as *const Self as usize;
        PRESENTER_SEARCH_COUNTS.with(|counts| counts.borrow().get(&key).copied().unwrap_or(0))
    }

    #[cfg(test)]
    fn note_presenter_search(&self) {
        let key = self as *const Self as usize;
        PRESENTER_SEARCH_COUNTS.with(|counts| {
            let mut counts = counts.borrow_mut();
            *counts.entry(key).or_default() += 1;
        });
    }
}

fn concrete_tab_item(item: Rc<dyn CustomTabViewItemExt>) -> Rc<CustomTabViewItem> {
    assert!(
        item.as_any().is::<CustomTabViewItem>(),
        "CustomTabView accepts only CustomTabViewItem implementations"
    );
    // `as_any` above verifies the concrete type before the data pointer is recovered. The
    // generated extension trait intentionally erases the Rc for the generic ListExt surface.
    let raw = Rc::into_raw(item) as *const ();
    // SAFETY: the checked Any type is exactly CustomTabViewItem, and the Rc strong count is
    // transferred from the erased pointer without changing ownership.
    unsafe { Rc::from_raw(raw as *const CustomTabViewItem) }
}

fn concrete_element<T: 'static>(element: Rc<dyn UIElementExt>) -> Rc<T> {
    assert!(element.as_any().is::<T>());
    let raw = Rc::into_raw(element) as *const ();
    // SAFETY: the checked Any type is exactly T, and the erased Rc strong count is transferred.
    unsafe { Rc::from_raw(raw as *const T) }
}

#[cfg(test)]
thread_local! {
    static APPEARANCE_REFRESH_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn appearance_refresh_count_for_test() -> usize {
    APPEARANCE_REFRESH_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ui::{ContentControlExt, UIElement, UIElementExt, layout_root};
    use std::cell::Cell;
    use std::rc::Rc;

    /// The first icon element painted by `button`, for identity checks.
    fn glyph_element(button: &Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
        crate::core::visual_tree::find_all::<crate::core::ui::IconSourceElement>(button.as_ref())
            .into_iter()
            .next()
            .expect("a painted glyph")
    }

    struct AppearanceFixture {
        dark: Rc<Cell<bool>>,
        view: Rc<CustomTabView>,
        first: Rc<CustomTabViewItem>,
        root: Rc<dyn UIElementExt>,
    }

    /// Mounts a view after `configure` has set the application environment, with a test
    /// platform appearance provider (light).
    fn appearance_fixture(
        configure: impl FnOnce(&crate::core::environment::EnvironmentContext),
    ) -> AppearanceFixture {
        use crate::core::theme::set_platform_appearance_provider;
        configure(&crate::core::environment::application_environment());
        let dark = Rc::new(Cell::new(false));
        let provider_dark = Rc::clone(&dark);
        set_platform_appearance_provider(Some(Rc::new(move || Some(provider_dark.get()))));
        let first = CustomTabViewItem::new_item();
        let view = CustomTabView::new_view();
        view.set_children(vec![first.clone(), CustomTabViewItem::new_item()]);
        view.set_show_add_button(true);
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(
            &root,
            Size {
                width: 600.0,
                height: 200.0,
            },
        );
        AppearanceFixture {
            dark,
            view,
            first,
            root,
        }
    }

    fn reset_appearance_environment() {
        use crate::core::theme::{
            ForegroundBrushEnvironment, SecondaryBrushEnvironment, set_platform_appearance_provider,
        };
        let environment = crate::core::environment::application_environment();
        environment.clear::<ForegroundBrushEnvironment>();
        environment.clear::<SecondaryBrushEnvironment>();
        set_platform_appearance_provider(None);
    }

    /// Issue #370 re-review: with the platform-default foreground, a published appearance change
    /// repaints the view in place exactly once (no explicit refresh), keeping item, close-glyph
    /// and add-glyph identities, and the view stops following once it unmounts.
    #[test]
    fn a_default_foreground_view_follows_an_appearance_change_in_place() {
        use crate::core::theme::notify_platform_appearance_changed;
        let fixture = appearance_fixture(|_| {});
        let size = Size {
            width: 600.0,
            height: 200.0,
        };
        let close = glyph_element(&fixture.first.close_button());
        let add = glyph_element(&fixture.view.add_button().expect("shown add button"));
        let rebuilds = fixture.first.close_button_glyph_rebuild_count_for_test();
        let refreshes = appearance_refresh_count_for_test();
        let light = (
            fixture.view.content_background(),
            fixture.first.chrome_background(),
        );

        fixture.dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(
            appearance_refresh_count_for_test(),
            refreshes + 1,
            "one effective refresh"
        );
        layout_root(&fixture.root, size);
        let after = (
            fixture.view.content_background(),
            fixture.first.chrome_background(),
        );
        assert_ne!(after.0, light.0, "content background follows");
        assert_ne!(after.1, light.1, "header background follows");
        assert!(
            Rc::ptr_eq(&fixture.view.children_values()[0], &fixture.first),
            "same item"
        );
        assert!(
            Rc::ptr_eq(&glyph_element(&fixture.first.close_button()), &close),
            "close glyph kept"
        );
        assert!(
            Rc::ptr_eq(
                &glyph_element(&fixture.view.add_button().expect("add")),
                &add
            ),
            "add glyph kept"
        );
        assert_eq!(
            fixture.first.close_button_glyph_rebuild_count_for_test(),
            rebuilds,
            "the glyph is recolored, not rebuilt"
        );

        crate::core::ui::unmount_subtree(&fixture.root);
        fixture.dark.set(false);
        notify_platform_appearance_changed();
        assert_eq!(
            fixture.view.content_background(),
            after.0,
            "an unmounted view no longer follows"
        );
        reset_appearance_environment();
    }

    /// Issue #370 re-review: a concrete foreground ignores appearance-only notifications: no
    /// refresh, no palette change, no glyph rebuild, same glyph identity.
    #[test]
    fn a_concrete_foreground_view_ignores_an_appearance_change() {
        use crate::core::graphics::{Brush, Color};
        use crate::core::theme::{
            BrushStyle, ForegroundBrushEnvironment, notify_platform_appearance_changed,
        };
        let fixture = appearance_fixture(|environment| {
            environment.set::<ForegroundBrushEnvironment>(BrushStyle::Value(Brush::Solid(
                Color::rgb(20, 20, 20),
            )));
        });
        let close = glyph_element(&fixture.first.close_button());
        let rebuilds = fixture.first.close_button_glyph_rebuild_count_for_test();
        let refreshes = appearance_refresh_count_for_test();
        let before = (
            fixture.view.content_background(),
            fixture.first.chrome_background(),
        );

        fixture.dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(
            appearance_refresh_count_for_test(),
            refreshes,
            "no appearance refresh"
        );
        assert_eq!(
            (
                fixture.view.content_background(),
                fixture.first.chrome_background()
            ),
            before
        );
        assert_eq!(
            fixture.first.close_button_glyph_rebuild_count_for_test(),
            rebuilds
        );
        assert!(Rc::ptr_eq(
            &glyph_element(&fixture.first.close_button()),
            &close
        ));
        reset_appearance_environment();
    }

    /// Issue #370 re-review: a semantic alias counts by what it resolves to: an alias ending in
    /// the platform default follows, an alias ending in a concrete brush does not.
    #[test]
    fn a_semantic_alias_follows_only_when_it_resolves_to_the_default() {
        use crate::core::graphics::{Brush, Color};
        use crate::core::theme::{
            BrushStyle, ForegroundBrushEnvironment, SecondaryBrushEnvironment,
            notify_platform_appearance_changed,
        };
        let fixture = appearance_fixture(|environment| {
            environment.set::<ForegroundBrushEnvironment>(BrushStyle::Secondary);
        });
        let refreshes = appearance_refresh_count_for_test();
        fixture.dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(
            appearance_refresh_count_for_test(),
            refreshes + 1,
            "default alias follows"
        );
        crate::core::ui::unmount_subtree(&fixture.root);
        reset_appearance_environment();

        let fixture = appearance_fixture(|environment| {
            environment.set::<ForegroundBrushEnvironment>(BrushStyle::Secondary);
            environment.set::<SecondaryBrushEnvironment>(BrushStyle::Value(Brush::Solid(
                Color::rgb(240, 240, 240),
            )));
        });
        let refreshes = appearance_refresh_count_for_test();
        fixture.dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(
            appearance_refresh_count_for_test(),
            refreshes,
            "concrete alias ignores"
        );
        reset_appearance_environment();
    }

    /// Issue #347 review: with the foreground left at the platform default, an explicit
    /// `refresh_theme` after the platform appearance changes repaints the view's content
    /// background, the tab header background and the close and add glyphs, keeping the same
    /// items.
    #[test]
    fn refresh_theme_follows_a_platform_appearance_change() {
        use crate::core::theme::set_platform_appearance_provider;
        use crate::{CustomTabCloseButton, CustomTabViewItemExt};
        let dark = Rc::new(Cell::new(false));
        let provider_dark = Rc::clone(&dark);
        set_platform_appearance_provider(Some(Rc::new(move || Some(provider_dark.get()))));

        let first = CustomTabViewItem::new_item();
        let view = CustomTabView::new_view();
        view.set_children(vec![first.clone(), CustomTabViewItem::new_item()]);
        view.set_show_add_button(true);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 600.0,
            height: 200.0,
        };
        layout_root(&root, size);
        let glyph = |node: Rc<dyn UIElementExt>| {
            node.as_any()
                .downcast_ref::<CustomTabCloseButton>()
                .expect("close-slot button")
                .painted_glyph_brush_for_test()
        };
        let snapshot = || {
            (
                view.content_background(),
                first.chrome_background(),
                glyph(first.close_button()),
                glyph(view.add_button().expect("shown add button")),
            )
        };
        let light = snapshot();
        assert!(light.2.is_some() && light.3.is_some(), "glyphs are painted");

        dark.set(true);
        view.refresh_theme();
        layout_root(&root, size);
        let after = snapshot();
        assert!(
            Rc::ptr_eq(&view.children_values()[0], &first),
            "same item identity"
        );
        assert_ne!(
            after.0, light.0,
            "content background follows the appearance"
        );
        assert_ne!(after.1, light.1, "header background follows the appearance");
        assert_ne!(after.2, light.2, "close glyph follows the appearance");
        assert_ne!(after.3, light.3, "add glyph follows the appearance");
        set_platform_appearance_provider(None);
    }

    /// Every solid shape brush drawn below `element`.
    fn drawn_brushes(element: &Rc<dyn UIElementExt>) -> Vec<crate::core::graphics::Brush> {
        use crate::core::graphics::{RenderCommand, RenderGroup, RenderTree};
        fn walk(group: &RenderGroup, out: &mut Vec<crate::core::graphics::Brush>) {
            for command in &group.commands {
                match command {
                    RenderCommand::FillPath { brush, .. }
                    | RenderCommand::StrokePath { brush, .. }
                    | RenderCommand::FillRect { brush, .. } => out.push(brush.clone()),
                    _ => {}
                }
            }
            group.children.iter().for_each(|child| walk(child, out));
        }
        let mut out = Vec::new();
        walk(&RenderTree::new::<()>(element).root, &mut out);
        out
    }

    /// Docking calls `refresh_theme` when only the accent changes. The active frame resolves its
    /// line while painting, so its own group has to be re-recorded.
    #[test]
    fn refresh_theme_repaints_the_active_frame_and_outline_in_the_new_accent() {
        use crate::core::graphics::{Brush, Color};
        use crate::core::theme::{BrushStyle, PrimaryBrushEnvironment};
        use crate::core::ui::{InvalidationKind, RelayoutHost};
        type Requests = Rc<RefCell<Vec<(u64, InvalidationKind)>>>;
        struct RecordingHost(Requests);
        impl RelayoutHost for RecordingHost {
            fn request_relayout(&self, group: u64, kind: InvalidationKind) {
                self.0.borrow_mut().push((group, kind));
            }
        }
        let accent = |color: Color| {
            crate::core::environment::application_environment()
                .set::<PrimaryBrushEnvironment>(BrushStyle::Value(color.into()));
        };
        let (blue, red) = (Color::rgb(0, 0, 255), Color::rgb(255, 0, 0));
        accent(blue);
        let first = CustomTabViewItem::new_item();
        let view = CustomTabView::new_view();
        view.set_children(vec![first.clone(), CustomTabViewItem::new_item()]);
        view.set_connected_chrome(true);
        view.set_active_chrome(true);
        first.set_active_document_marker_visible(true);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 300.0,
            height: 200.0,
        };
        layout_root(&root, size);
        assert!(drawn_brushes(&root).contains(&Brush::Solid(blue)));

        let requests = Requests::default();
        view.as_ui_element()
            .set_invalidate_host(Some(Rc::new(RecordingHost(Rc::clone(&requests)))));
        accent(red);
        view.refresh_theme();
        view.as_ui_element().set_invalidate_host(None);
        let frame = view.__template_root().unwrap().visual_children()[OPEN_OUTLINE].clone();
        assert!(
            requests
                .borrow()
                .contains(&(frame.render_group_id(), InvalidationKind::Render)),
            "the frame is re-recorded"
        );
        layout_root(&root, size);
        let brushes = drawn_brushes(&root);
        assert!(brushes.contains(&Brush::Solid(red)));
        assert!(!brushes.contains(&Brush::Solid(blue)), "{brushes:?}");
        crate::core::environment::application_environment().clear::<PrimaryBrushEnvironment>();
    }

    /// The page joint lies under the page, in the selected header's own fill.
    #[test]
    fn a_connected_view_closes_the_boundary_under_the_page() {
        let view = CustomTabView::new_view();
        view.set_children(vec![CustomTabViewItem::new_item()]);
        view.set_connected_chrome(true);
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(
            &root,
            Size {
                width: 300.0,
                height: 200.0,
            },
        );
        assert_eq!(
            view.header_fill(),
            view.children_values()[0].chrome_background()
        );
        assert_eq!(
            view.header_fill(),
            elwindui::core::theme::BrushStyle::Background
        );
        let strip: Option<Rc<CustomTabStripPresenter>> =
            view.strip_presenter().and_then(|strip| strip.upgrade());
        assert_eq!(strip.unwrap().joint_fill_for_test(), view.header_fill());
    }

    #[test]
    fn connected_strip_draws_the_content_frame_open_on_its_side() {
        use crate::core::graphics::PathCommand;
        use crate::core::layout::Visibility;
        let view = CustomTabView::new_view();
        view.set_children(vec![
            CustomTabViewItem::new_item(),
            CustomTabViewItem::new_item(),
        ]);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 300.0,
            height: 200.0,
        };
        layout_root(&root, size);
        let frames = view.__template_root().unwrap().visual_children();
        let (closed, background, open) = (
            frames[CLOSED_FRAME].clone(),
            frames[OPEN_BACKGROUND].clone(),
            frames[OPEN_OUTLINE].clone(),
        );
        // A generic page is open onto its strip too: a closed frame would draw a second line
        // along the baseline and keep it under the selected tab.
        assert_eq!(closed.visibility(), Visibility::Collapsed);
        assert_eq!(background.visibility(), Visibility::Visible);
        assert_eq!(background.arranged_height(), Some(160.0));
        assert_eq!(open.visibility(), Visibility::Collapsed);

        view.set_connected_chrome(true);
        layout_root(&root, size);
        assert_eq!(closed.visibility(), Visibility::Collapsed);
        assert_eq!(background.visibility(), Visibility::Collapsed);
        assert_eq!(open.visibility(), Visibility::Visible);
        assert_eq!(open.arranged_height(), Some(168.0));
        assert_eq!(open.arranged_width(), Some(300.0));
        assert_eq!(open.arranged_offset().map(|offset| offset.x), Some(0.0));

        // Sides start on the strip edge with square corners; only the far corners are rounded.
        for (side, near, far) in [
            (TabStripPosition::Top, 0.0, 167.5),
            (TabStripPosition::Bottom, 168.0, 0.5),
        ] {
            let path = open_frame_path(
                Size {
                    width: 300.0,
                    height: 168.0,
                },
                side,
                0.5,
            )
            .unwrap();
            let commands = path.commands();
            assert_eq!(
                commands.first(),
                Some(&PathCommand::MoveTo(Point { x: 0.5, y: near }))
            );
            assert_eq!(
                commands.last(),
                Some(&PathCommand::LineTo(Point { x: 299.5, y: near }))
            );
            assert!(commands.iter().any(|command| matches!(
                command,
                PathCommand::LineTo(Point { x, y }) if *x == 295.5 && *y == far
            )));
            assert!(
                !commands
                    .iter()
                    .any(|command| matches!(command, PathCommand::Close))
            );
        }
    }
    #[test]
    fn docking_pin_press_consumes_selection_and_drag_and_invokes_once_on_release() {
        use crate::core::input::{RawPointerEvent, RawPointerEventKind};
        use crate::{ChromeIcon, CustomTabCloseButton, CustomTabCloseButtonExt};
        let view = CustomTabView::new_view();
        view.set_connected_chrome(true);
        let first = CustomTabViewItem::new_item();
        let second = CustomTabViewItem::new_item();
        let pin_count = Rc::new(Cell::new(0));
        let pins = pin_count.clone();
        second.set_document_pin_action(true, Rc::new(move || pins.set(pins.get() + 1)));
        view.replace_children(vec![first, second.clone()]);
        let drag_count = Rc::new(Cell::new(0));
        let drags = drag_count.clone();
        view.set_on_tab_drag_started(Box::new(move |_| drags.set(drags.get() + 1)));
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(
            &root,
            Size {
                width: 400.0,
                height: 160.0,
            },
        );
        let pin = crate::core::visual_tree::find_all::<CustomTabCloseButton>(second.as_ref())
            .into_iter()
            .find(|node| {
                node.as_any()
                    .downcast_ref::<CustomTabCloseButton>()
                    .is_some_and(|button| button.glyph_kind() == ChromeIcon::Pin)
            })
            .expect("pin action");
        let button = pin
            .as_any()
            .downcast_ref::<CustomTabCloseButton>()
            .expect("pin button");
        assert!(
            button.slot_visible(),
            "enabled pin must reserve its action slot"
        );
        assert_eq!(pin.arranged_width(), Some(24.0));
        assert_eq!(pin.arranged_height(), Some(24.0));
        let mut point = Point { x: 12.0, y: 12.0 };
        let mut current = Some(pin.clone());
        while let Some(node) = current {
            let offset = node.arranged_offset().expect("arranged action");
            point.x += offset.x;
            point.y += offset.y;
            current = node.visual_parent();
        }
        let mut hit = crate::core::ui::hit_test(&root, point);
        let mut hit_pin = false;
        while let Some(node) = hit {
            hit_pin |= Rc::ptr_eq(&node, &pin);
            hit = node.visual_parent();
        }
        assert!(hit_pin, "pin point {point:?} must hit its action subtree");
        let dispatcher = crate::core::input::PointerDispatcher::new();
        let focus = crate::core::focus::FocusTracker::new();
        for (index, kind) in [
            RawPointerEventKind::Moved,
            RawPointerEventKind::Pressed(MouseButton::Left),
            RawPointerEventKind::Moved,
            RawPointerEventKind::Released(MouseButton::Left),
        ]
        .into_iter()
        .enumerate()
        {
            let position = Point {
                x: point.x + if index >= 2 { 6.0 } else { 0.0 },
                y: point.y,
            };
            dispatcher.handle(
                &root,
                &focus,
                RawPointerEvent {
                    kind,
                    position,
                    screen_position: Some(position),
                    modifiers: Default::default(),
                    timestamp_ms: index as f64,
                },
            );
            // The native host performs this pass after hover reveals its glyph. Keep the
            // reserved action geometry valid before the next independently dispatched input.
            layout_root(
                &root,
                Size {
                    width: 400.0,
                    height: 160.0,
                },
            );
        }
        assert_eq!(pin_count.get(), 1);
        assert_eq!(view.selected_index(), 0);
        assert_eq!(drag_count.get(), 0);
    }

    #[elwindui_macros::class(inherits = elwindui_core::ui::UIElement)]
    struct SelectionPageProbe {
        measure_count: Cell<usize>,
        reported_size: Size,
    }

    #[elwindui_macros::class]
    impl SelectionPageProbe {
        #[overrides]
        fn measure_override(&self, _available: Size) -> Size {
            self.measure_count.set(self.measure_count.get() + 1);
            self.reported_size
        }

        fn construct(reported_size: Size) -> Self {
            Self {
                base: UIElement::construct(),
                measure_count: Cell::new(0),
                reported_size,
            }
        }
    }

    impl SelectionPageProbe {
        fn reset_counts(&self) {
            self.measure_count.set(0);
        }
    }

    fn probe_view(count: usize) -> (Rc<CustomTabView>, Vec<Rc<SelectionPageProbe>>) {
        let view = CustomTabView::new_view();
        let mut probes = Vec::with_capacity(count);
        let mut items = Vec::with_capacity(count);
        for index in 0..count {
            let probe = SelectionPageProbe::new(Size {
                width: 40.0 + index as f32,
                height: 20.0,
            });
            let item = CustomTabViewItem::new_item();
            item.set_content(probe.clone());
            probes.push(probe);
            items.push(item);
        }
        view.replace_children(items);
        (view, probes)
    }

    #[test]
    fn selection_only_updates_do_not_enter_structural_reconciliation() {
        let view = CustomTabView::new_view();
        let items = (0..5)
            .map(|index| {
                let item = CustomTabViewItem::new_item();
                item.set_header(format!("item-{index}"));
                item
            })
            .collect();
        view.replace_children(items);
        let structural_count = view.structural_reconciliation_count_for_test();

        for index in [1, 2, 3, 4, 1] {
            assert!(view.select_index(index));
        }

        assert_eq!(
            view.structural_reconciliation_count_for_test(),
            structural_count
        );
    }

    #[test]
    #[should_panic(expected = "same CustomTabViewItem twice")]
    fn structural_updates_still_validate_duplicate_items() {
        let view = CustomTabView::new_view();
        let item = CustomTabViewItem::new_item();
        view.replace_children(vec![item.clone()]);
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(
            &root,
            Size {
                width: 240.0,
                height: 120.0,
            },
        );
        view.replace_children(vec![item.clone(), item]);
    }

    #[test]
    fn twenty_four_tab_selection_keeps_retained_runtime_and_update_budget() {
        let (view, probes) = probe_view(24);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 320.0,
            height: 180.0,
        };
        layout_root(&root, size);

        let items = view.children_values();
        let original_items = items.clone();
        let (_, content) = view.presenters();
        let content = content.expect("the tab view should retain its content presenter");
        let structural_reconciles = view.structural_reconciliation_count_for_test();
        let content_reconciles = content.structural_reconciliation_count_for_test();
        let presenter_searches = view.presenter_search_count_for_test();

        for selected in [1, 7, 15, 23, 3] {
            let before_updates = items
                .iter()
                .map(|item| item.presentation_update_count_for_test())
                .collect::<Vec<_>>();
            for probe in &probes {
                probe.reset_counts();
            }

            assert!(view.select_index(selected));
            layout_root(&root, size);

            let header_updates = items
                .iter()
                .zip(before_updates)
                .map(|(item, before)| item.presentation_update_count_for_test() - before)
                .sum::<usize>();
            assert!(
                header_updates <= 2,
                "selection updated {header_updates} tab headers"
            );
            assert!(
                probes
                    .iter()
                    .enumerate()
                    .all(|(index, probe)| index == selected || probe.measure_count.get() == 0),
                "selection measured a hidden page"
            );
            assert!(
                view.children_values()
                    .iter()
                    .zip(original_items.iter())
                    .all(|(current, original)| Rc::ptr_eq(current, original)),
                "selection replaced a retained tab wrapper"
            );
            let (_, current_content) = view.presenters();
            let current_content = current_content.expect("content presenter should remain cached");
            assert!(Rc::ptr_eq(&content, &current_content));
            for (index, probe) in probes.iter().enumerate() {
                let expected: Rc<dyn UIElementExt> = probe.clone();
                let actual = content
                    .content_for_test(index)
                    .expect("every tab page should remain retained");
                assert!(Rc::ptr_eq(&actual, &expected));
            }
            assert_eq!(
                view.structural_reconciliation_count_for_test(),
                structural_reconciles
            );
            assert_eq!(
                content.structural_reconciliation_count_for_test(),
                content_reconciles
            );
            assert_eq!(view.presenter_search_count_for_test(), presenter_searches);
        }
    }

    #[test]
    fn unchanged_theme_refresh_does_not_reapply_tab_presentation_or_rebuild_close_glyphs() {
        let (view, _) = probe_view(4);
        let root: Rc<dyn UIElementExt> = view.clone();
        layout_root(
            &root,
            Size {
                width: 320.0,
                height: 180.0,
            },
        );
        let items = view.children_values();
        let presentation_before = view.presentation_apply_count_for_test();
        let glyphs_before = items
            .iter()
            .map(|item| item.close_button_glyph_rebuild_count_for_test())
            .collect::<Vec<_>>();

        view.refresh_theme();

        assert_eq!(
            view.presentation_apply_count_for_test(),
            presentation_before,
            "a theme refresh with unchanged presentation inputs must not rewrite presenters"
        );
        assert_eq!(
            items
                .iter()
                .map(|item| item.close_button_glyph_rebuild_count_for_test())
                .collect::<Vec<_>>(),
            glyphs_before,
            "an unchanged close-glyph presentation must not clear/recreate its child"
        );
    }
}

impl ListExt<dyn CustomTabViewItemExt> for CustomTabView {
    fn add(&self, item: Rc<dyn CustomTabViewItemExt>) {
        let mut children = self.children_values();
        children.push(concrete_tab_item(item));
        self.set_children_internal(children);
    }

    fn insert(&self, index: usize, item: Rc<dyn CustomTabViewItemExt>) {
        let mut children = self.children_values();
        let index = index.min(children.len());
        children.insert(index, concrete_tab_item(item));
        self.set_children_internal(children);
    }

    fn remove(&self, item: &Rc<dyn CustomTabViewItemExt>) -> bool {
        let mut children = self.children_values();
        let Some(index) = children.iter().position(|candidate| {
            let candidate: Rc<dyn CustomTabViewItemExt> = candidate.clone();
            Rc::ptr_eq(&candidate, item)
        }) else {
            return false;
        };
        children.remove(index);
        self.set_children_internal(children);
        true
    }

    fn remove_at(&self, index: usize) -> Rc<dyn CustomTabViewItemExt> {
        let mut children = self.children_values();
        let item = children.remove(index);
        self.set_children_internal(children);
        item
    }

    fn clear(&self) {
        self.set_children_internal(Vec::new());
    }

    fn len(&self) -> usize {
        self.children_values().len()
    }

    fn is_empty(&self) -> bool {
        self.children_values().is_empty()
    }

    fn to_vec(&self) -> Vec<Rc<dyn CustomTabViewItemExt>> {
        self.children_values()
            .into_iter()
            .map(|item| item as Rc<dyn CustomTabViewItemExt>)
            .collect()
    }
}

fn gesture_index(gesture: &TabGesture, view: &CustomTabView) -> usize {
    view.item_index_from_weak(&gesture.item).unwrap_or_else(|| {
        view.bound_items()
            .iter()
            .position(|item| {
                item.upgrade()
                    .is_some_and(|current: Rc<CustomTabViewItem>| {
                        let target: Option<Rc<CustomTabViewItem>> = gesture.item.upgrade();
                        target.is_some_and(|target| Rc::ptr_eq(&current, &target))
                    })
            })
            .unwrap_or(0)
    })
}
