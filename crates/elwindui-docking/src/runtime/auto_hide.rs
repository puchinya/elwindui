//! Retained four-sided auto-hide strip and Document popup.

use crate::DockItemId;
use crate::DockingControl;
use crate::core::base::{Point, Size, Vector};
use crate::core::graphics::Color;
use crate::core::input::{Key, KeyEventArgs, MouseButton, PointerEventArgs};
use crate::core::layout::{GridLength, HorizontalAlignment, VerticalAlignment, Visibility};
use crate::core::theme::BrushStyle;
use crate::core::ui::{
    ContentControlExt, ControlExt, Grid, GridExt, HorizontalLayout, HorizontalLayoutExt, LayoutExt,
    Rectangle, RectangleExt, ShapeExt, TextBlock, TextBlockExt, TextStyleOwner, UIElementExt,
    UnitPoint, VerticalLayout, VerticalLayoutExt, VisualTransform,
};
use crate::model::RootKind;
use crate::placement::DockSide;
use crate::runtime::metrics::{
    AUTO_HIDE_ENTRY_HEIGHT, AUTO_HIDE_ENTRY_SPACING, AUTO_HIDE_MARKER_SIZE,
    AUTO_HIDE_PANEL_HEADER_HEIGHT, AUTO_HIDE_RESIZE_GRIP_SIZE, AUTO_HIDE_STRIP_SIZE,
};
use crate::runtime::{accent_brush, dock_fill_brush, popup_base_brush, themed_brush};
use elwindui_custom_controls::{ChromeIcon, chrome_icon};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::f32::consts::FRAC_PI_2;
use std::rc::{Rc, Weak};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ExtentAxis {
    Horizontal,
    Vertical,
}

pub(crate) type AutoHideExtentCache = Rc<RefCell<BTreeMap<(DockItemId, ExtentAxis), f32>>>;

enum StripPanel {
    Horizontal(Rc<HorizontalLayout>),
    Vertical(Rc<VerticalLayout>),
}

impl StripPanel {
    fn element(&self) -> Rc<dyn UIElementExt> {
        match self {
            Self::Horizontal(panel) => panel.clone(),
            Self::Vertical(panel) => panel.clone(),
        }
    }

    fn clear(&self) {
        match self {
            Self::Horizontal(panel) => panel.children().clear(),
            Self::Vertical(panel) => panel.children().clear(),
        }
    }

    fn add(&self, entry: Rc<Grid>) {
        match self {
            Self::Horizontal(panel) => panel.children().add(entry),
            Self::Vertical(panel) => panel.children().add(entry),
        }
    }
}

#[derive(Clone)]
struct HeaderDragGesture {
    item: DockItemId,
    press_position: Point,
    press_screen_position: Option<Point>,
    last_position: Point,
    last_screen_position: Option<Point>,
    dragging: bool,
}

/// Title of one rail entry. Its Measure measures the title once and sizes the entry from it: the
/// title length (at least one entry height) runs along the rail, the rail width across it. Arrange
/// keeps the unrotated text rectangle intact inside a narrow side tab; a normal Grid cell would
/// clamp the title to the rail width before its presentation rotation is applied.
#[elwindui::component(inherits Control)]
pub(crate) struct StripEntryLabel {
    #[state(default = None)]
    text: Option<Rc<TextBlock>>,
    #[state(default = false)]
    vertical: bool,
    // A stack measures the title once with the label's constraint; a Grid cell would measure it
    // again at its resolved size.
    template: template_view!(|_this: Self| { HorizontalLayout {} }),
}

#[elwindui::component]
impl StripEntryLabel {
    #[overrides]
    fn on_apply_template(&self) {
        if let Some(root) = self.__template_root()
            && let Some(stack) = root
                .as_any()
                .downcast_ref::<crate::core::ui::HorizontalLayout>()
            && let Some(text) = self.text()
        {
            stack.children().add(text);
        }
    }

    #[overrides]
    fn measure_override(&self, _available: Size) -> Size {
        // The template is unbounded along the title, so this measures the title once at its
        // natural width and leaves the template measured for Arrange.
        if let Some(root) = self.__template_root() {
            root.measure(Size {
                width: f32::INFINITY,
                height: AUTO_HIDE_ENTRY_HEIGHT,
            });
        }
        let length = self.title_length();
        if self.vertical() {
            Size {
                width: AUTO_HIDE_STRIP_SIZE,
                height: length,
            }
        } else {
            // A Top/Bottom entry's cell takes the title height, as it did when the title was a
            // direct entry child; the rail marker aligns to that cell.
            Size {
                width: length,
                height: AUTO_HIDE_ENTRY_HEIGHT,
            }
        }
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        // The template is placed on the unrotated title rectangle, centered in the entry; the
        // stack then arranges the title once at that size.
        if let Some(root) = self.__template_root() {
            let length = self.title_length();
            root.arrange(crate::core::base::Rect {
                x: (final_size.width - length) * 0.5,
                y: (final_size.height - AUTO_HIDE_ENTRY_HEIGHT) * 0.5,
                width: length,
                height: AUTO_HIDE_ENTRY_HEIGHT,
            });
        }
        final_size
    }
}

impl StripEntryLabel {
    fn new_label(text: Rc<TextBlock>, vertical: bool) -> Rc<Self> {
        let label = Self::new();
        label.set_text(Some(text));
        label.set_vertical(vertical);
        label
    }

    /// The title's unrotated width from this layout's measurement, at least one entry height.
    /// Read from the template root (the one-child stack around the title), the direct child,
    /// so Measure depends only on a child's desired size, as in WinUI.
    fn title_length(&self) -> f32 {
        self.__template_root()
            .and_then(|root| root.measured_size())
            .map_or(0.0, |size| size.width)
            .max(AUTO_HIDE_ENTRY_HEIGHT)
    }
}

/// One item's entry on a strip. It lives as long as the item stays on that side, so a press on it
/// survives an update of the layout.
#[derive(Clone)]
struct StripEntry {
    side: DockSide,
    element: Rc<Grid>,
    marker: Rc<Rectangle>,
    hovered: Rc<Cell<bool>>,
    label: Rc<TextBlock>,
}

/// Only one auto-hide Document owns the open popup on a surface. Pane extent memory is deliberately
/// runtime-only and keyed by Document plus resize axis; it never enters Snapshot V2.
pub(crate) struct AutoHideOverlay {
    open: Rc<RefCell<Option<DockItemId>>>,
    open_context: Rc<RefCell<Option<(DockItemId, DockSide)>>>,
    remembered_extents: AutoHideExtentCache,
    /// The extent the open pane should have; `current_extent` is that limited to the surface.
    wanted_extent: Rc<Cell<f32>>,
    current_extent: Rc<Cell<f32>>,
    extent_limit: Rc<Cell<f32>>,
    /// The surface size the open pane is sized for, or `None` while that size is unknown.
    sized_for: Rc<Cell<Option<Size>>>,
    resize_gesture: Rc<Cell<Option<ResizeGesture>>>,
    suspended_resize: Option<(DockItemId, DockSide, ResizeGesture)>,
    header_gesture: Rc<RefCell<Option<HeaderDragGesture>>>,
    markers: Rc<RefCell<BTreeMap<DockItemId, StripEntry>>>,
    visual: Rc<Grid>,
    strips: [Rc<Grid>; 4],
    panels: [StripPanel; 4],
    pane: Rc<Grid>,
    backplate: Rc<Rectangle>,
    /// Transparent, hit-testable layer under the open pane over the main area. Like the light
    /// dismiss of WinUI.Dock's popup, a press outside the pane only dismisses it and never
    /// reaches the content underneath.
    dismiss_layer: Rc<Grid>,
    frame: Rc<Rectangle>,
    header: Rc<Grid>,
    page_host: Rc<Grid>,
    title: Rc<TextBlock>,
    pin_button: Rc<Grid>,
    close_button: Rc<Grid>,
    resize_grip: Rc<Grid>,
    pin_available: Rc<Cell<bool>>,
    close_available: Rc<Cell<bool>>,
    root_context: Rc<RefCell<RootKind>>,
}

/// A drag of the open pane's resize grip.
#[derive(Clone, Copy)]
struct ResizeGesture {
    start: Point,
    /// The shown extent when the grip was pressed.
    initial: f32,
    side: DockSide,
    /// The extent the pointer last asked for, not limited to the surface, or `None` while the
    /// grip was only pressed.
    dragged: Option<f32>,
}

impl ResizeGesture {
    fn drag_to(&mut self, position: Point) {
        let delta = match self.side {
            DockSide::Left => position.x - self.start.x,
            DockSide::Right => self.start.x - position.x,
            DockSide::Top => position.y - self.start.y,
            DockSide::Bottom => self.start.y - position.y,
        };
        if self.dragged.is_some() || delta != 0.0 {
            self.dragged = Some(self.initial + delta);
        }
    }

    /// The extent a release chooses over `wanted`. Returning to the start chooses none, and so
    /// does asking for more than `limit` while the pane is held there below its wanted extent.
    fn chosen(&self, wanted: f32, limit: f32) -> Option<f32> {
        let dragged = self.dragged?;
        (dragged != self.initial && (dragged < limit || wanted < limit))
            .then(|| dragged.clamp(1.0, limit))
    }
}

/// The parts of an [`AutoHideOverlay`] that size its open pane from the surface's size.
#[derive(Clone)]
pub(crate) struct PaneLayout {
    open_context: Rc<RefCell<Option<(DockItemId, DockSide)>>>,
    remembered_extents: AutoHideExtentCache,
    /// The extent the open pane should have; `current_extent` is that limited to the surface.
    wanted_extent: Rc<Cell<f32>>,
    current_extent: Rc<Cell<f32>>,
    extent_limit: Rc<Cell<f32>>,
    sized_for: Rc<Cell<Option<Size>>>,
    resize_gesture: Rc<Cell<Option<ResizeGesture>>>,
    strips: [Rc<Grid>; 4],
    pane: Rc<Grid>,
    backplate: Rc<Rectangle>,
    frame: Rc<Rectangle>,
    resize_grip: Rc<Grid>,
}

impl PaneLayout {
    /// Sizes the open pane again after the surface was arranged at another size.
    pub(crate) fn fit(&self, surface_size: Size) {
        if self.sized_for.get() == Some(surface_size) {
            return;
        }
        let open = self.open_context.borrow().clone();
        if let Some((item, side)) = open {
            self.configure(&item, side, surface_size);
        }
    }

    fn configure(&self, item: &DockItemId, side: DockSide, surface_size: Size) {
        let Size { width, height } = surface_size;
        if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
            // The surface has no size yet. `fit` sizes the pane once it has one.
            self.sized_for.set(None);
            return;
        }
        self.sized_for.set(Some(surface_size));
        let left_visible = self.strips[DockSide::Left.index()].visibility() == Visibility::Visible;
        let right_visible =
            self.strips[DockSide::Right.index()].visibility() == Visibility::Visible;
        let top_visible = self.strips[DockSide::Top.index()].visibility() == Visibility::Visible;
        let bottom_visible =
            self.strips[DockSide::Bottom.index()].visibility() == Visibility::Visible;
        let center_width = (width
            - if left_visible {
                AUTO_HIDE_STRIP_SIZE
            } else {
                0.0
            }
            - if right_visible {
                AUTO_HIDE_STRIP_SIZE
            } else {
                0.0
            })
        .max(1.0);
        let center_height = (height
            - if top_visible {
                AUTO_HIDE_STRIP_SIZE
            } else {
                0.0
            }
            - if bottom_visible {
                AUTO_HIDE_STRIP_SIZE
            } else {
                0.0
            })
        .max(1.0);
        let axis = axis_for_side(side);
        let available_extent = match axis {
            ExtentAxis::Horizontal => center_width,
            ExtentAxis::Vertical => center_height,
        };
        let limit = (available_extent - 160.0).max(1.0);
        // The cache keeps the extent the user has, from the first opening on. Limiting it to this
        // surface changes only what is shown, and a surface too small for a third of it has no
        // initial extent to keep.
        let key = (item.clone(), axis);
        let initial_extent = available_extent / 3.0;
        let mut remembered = self.remembered_extents.borrow_mut();
        if initial_extent <= limit {
            remembered.entry(key.clone()).or_insert(initial_extent);
        }
        let wanted = remembered.get(&key).copied().unwrap_or(initial_extent);
        drop(remembered);
        self.wanted_extent.set(wanted);
        let dragged = self
            .resize_gesture
            .get()
            .and_then(|gesture| gesture.dragged);
        let extent = dragged.unwrap_or(wanted).clamp(1.0, limit);
        self.current_extent.set(extent);
        self.extent_limit.set(limit);
        let pane_width = match axis {
            ExtentAxis::Horizontal => extent,
            ExtentAxis::Vertical => center_width,
        };
        let pane_height = match axis {
            ExtentAxis::Horizontal => center_height,
            ExtentAxis::Vertical => extent,
        };
        self.pane.set_min_width(pane_width);
        self.pane.set_max_width(pane_width);
        self.pane.set_min_height(pane_height);
        self.pane.set_max_height(pane_height);
        self.pane.set_horizontal_alignment(match side {
            DockSide::Left => HorizontalAlignment::Left,
            DockSide::Right => HorizontalAlignment::Right,
            DockSide::Top | DockSide::Bottom => HorizontalAlignment::Stretch,
        });
        self.pane.set_vertical_alignment(match side {
            DockSide::Top => VerticalAlignment::Top,
            DockSide::Bottom => VerticalAlignment::Bottom,
            DockSide::Left | DockSide::Right => VerticalAlignment::Stretch,
        });
        self.frame.set_min_width(pane_width);
        self.frame.set_max_width(pane_width);
        self.backplate.set_min_width(pane_width);
        self.backplate.set_max_width(pane_width);
        self.frame.set_min_height(pane_height);
        self.frame.set_max_height(pane_height);
        self.backplate.set_min_height(pane_height);
        self.backplate.set_max_height(pane_height);
        self.frame.set_horizontal_alignment(match side {
            DockSide::Left => HorizontalAlignment::Left,
            DockSide::Right => HorizontalAlignment::Right,
            DockSide::Top | DockSide::Bottom => HorizontalAlignment::Stretch,
        });
        self.frame.set_vertical_alignment(match side {
            DockSide::Top => VerticalAlignment::Top,
            DockSide::Bottom => VerticalAlignment::Bottom,
            DockSide::Left | DockSide::Right => VerticalAlignment::Stretch,
        });
        self.backplate.set_horizontal_alignment(match side {
            DockSide::Left => HorizontalAlignment::Left,
            DockSide::Right => HorizontalAlignment::Right,
            DockSide::Top | DockSide::Bottom => HorizontalAlignment::Stretch,
        });
        self.backplate.set_vertical_alignment(match side {
            DockSide::Top => VerticalAlignment::Top,
            DockSide::Bottom => VerticalAlignment::Bottom,
            DockSide::Left | DockSide::Right => VerticalAlignment::Stretch,
        });
        self.configure_resize_grip(side, center_width, center_height);
    }

    fn configure_resize_grip(&self, side: DockSide, width: f32, height: f32) {
        self.resize_grip.set_attached("Grid", "row", 0i32);
        self.resize_grip.set_attached("Grid", "column", 0i32);
        match side {
            DockSide::Left => {
                self.resize_grip.set_width(AUTO_HIDE_RESIZE_GRIP_SIZE);
                self.resize_grip.set_height(height);
                self.resize_grip
                    .set_horizontal_alignment(HorizontalAlignment::Right);
                self.resize_grip
                    .set_vertical_alignment(VerticalAlignment::Stretch);
            }
            DockSide::Right => {
                self.resize_grip.set_width(AUTO_HIDE_RESIZE_GRIP_SIZE);
                self.resize_grip.set_height(height);
                self.resize_grip
                    .set_horizontal_alignment(HorizontalAlignment::Left);
                self.resize_grip
                    .set_vertical_alignment(VerticalAlignment::Stretch);
            }
            DockSide::Top => {
                self.resize_grip.set_width(width);
                self.resize_grip.set_height(AUTO_HIDE_RESIZE_GRIP_SIZE);
                self.resize_grip
                    .set_horizontal_alignment(HorizontalAlignment::Stretch);
                self.resize_grip
                    .set_vertical_alignment(VerticalAlignment::Bottom);
            }
            DockSide::Bottom => {
                self.resize_grip.set_width(width);
                self.resize_grip.set_height(AUTO_HIDE_RESIZE_GRIP_SIZE);
                self.resize_grip
                    .set_horizontal_alignment(HorizontalAlignment::Stretch);
                self.resize_grip
                    .set_vertical_alignment(VerticalAlignment::Top);
            }
        }
    }
}

impl AutoHideOverlay {
    pub(crate) fn new() -> Self {
        Self::with_extent_cache(AutoHideExtentCache::default())
    }

    pub(crate) fn with_extent_cache(remembered_extents: AutoHideExtentCache) -> Self {
        let visual = Grid::new();
        visual.set_rows(vec![
            GridLength::Auto,
            GridLength::Star(1.0),
            GridLength::Auto,
        ]);
        visual.set_columns(vec![
            GridLength::Auto,
            GridLength::Star(1.0),
            GridLength::Auto,
        ]);

        let strips: [Rc<Grid>; 4] = std::array::from_fn(|index| {
            let strip = Grid::new();
            // WinUI.Dock's `Sidebar` has no background of its own.
            strip.set_background(Some(Color::TRANSPARENT.into()));
            strip.set_visibility(Visibility::Collapsed);
            strip.set_attached("DockSurface", "side", index as i32);
            match index {
                0 => {
                    strip.set_width(AUTO_HIDE_STRIP_SIZE);
                    strip.set_attached("Grid", "row", 1i32);
                    strip.set_attached("Grid", "column", 0i32);
                }
                1 => {
                    strip.set_height(AUTO_HIDE_STRIP_SIZE);
                    strip.set_attached("Grid", "row", 0i32);
                    strip.set_attached("Grid", "column", 1i32);
                }
                2 => {
                    strip.set_width(AUTO_HIDE_STRIP_SIZE);
                    strip.set_attached("Grid", "row", 1i32);
                    strip.set_attached("Grid", "column", 2i32);
                }
                _ => {
                    strip.set_height(AUTO_HIDE_STRIP_SIZE);
                    strip.set_attached("Grid", "row", 2i32);
                    strip.set_attached("Grid", "column", 1i32);
                }
            }
            visual.children().add(strip.clone());
            strip
        });

        let panels: [StripPanel; 4] = std::array::from_fn(|index| {
            let panel = if matches!(index, 0 | 2) {
                let panel = VerticalLayout::new();
                panel.set_spacing(AUTO_HIDE_ENTRY_SPACING);
                StripPanel::Vertical(panel)
            } else {
                let panel = HorizontalLayout::new();
                panel.set_spacing(AUTO_HIDE_ENTRY_SPACING);
                StripPanel::Horizontal(panel)
            };
            strips[index].children().add(panel.element());
            panel
        });

        let pane = Grid::new();
        pane.set_rows(vec![GridLength::Star(1.0)]);
        pane.set_columns(vec![GridLength::Star(1.0)]);
        let body = Grid::new();
        body.set_rows(vec![
            GridLength::Fixed(AUTO_HIDE_PANEL_HEADER_HEIGHT),
            GridLength::Star(1.0),
        ]);
        body.set_columns(vec![GridLength::Star(1.0)]);
        pane.children().add(body.clone());
        // The reference pane is an opaque base (`SolidBackgroundFillColorBase`, the backplate)
        // under the translucent dock fill (`DockFillDefaultBrush`) drawn here.
        pane.set_background(Some(dock_fill_brush()));
        pane.set_visibility(Visibility::Collapsed);
        pane.set_attached("Grid", "row", 1i32);
        pane.set_attached("Grid", "column", 1i32);

        let dismiss_layer = Grid::new();
        dismiss_layer.set_background(Some(Color::TRANSPARENT.into()));
        dismiss_layer.set_hit_test_visible(true);
        dismiss_layer.set_visibility(Visibility::Collapsed);
        dismiss_layer.set_attached("Grid", "row", 1i32);
        dismiss_layer.set_attached("Grid", "column", 1i32);
        visual.children().add(dismiss_layer.clone());

        let backplate = Rectangle::new();
        backplate.set_fill(Some(popup_base_brush()));
        backplate.set_corner_radius(4.0);
        backplate.set_hit_test_visible(false);
        backplate.set_visibility(Visibility::Collapsed);
        backplate.set_attached("Grid", "row", 1i32);
        backplate.set_attached("Grid", "column", 1i32);
        visual.children().add(backplate.clone());
        visual.children().add(pane.clone());

        let frame = Rectangle::new();
        frame.set_fill(None);
        frame.set_stroke(Some(accent_brush()));
        frame.set_stroke_width(1.0);
        frame.set_corner_radius(4.0);
        frame.set_hit_test_visible(false);
        frame.set_visibility(Visibility::Collapsed);
        frame.set_attached("Grid", "row", 1i32);
        frame.set_attached("Grid", "column", 1i32);
        visual.children().add(frame.clone());

        let header = Grid::new();
        header.set_height(AUTO_HIDE_PANEL_HEADER_HEIGHT);
        header.set_rows(vec![GridLength::Star(1.0)]);
        // Reference popup header: 4 px border padding plus an 8 px content margin on each side.
        header.set_columns(vec![
            GridLength::Fixed(12.0),
            GridLength::Star(1.0),
            GridLength::Auto,
            GridLength::Auto,
            GridLength::Fixed(12.0),
        ]);
        header.set_background(Some(dock_fill_brush()));
        header.set_attached("Grid", "row", 0i32);
        header.set_attached("Grid", "column", 0i32);
        body.children().add(header.clone());

        let title = TextBlock::new();
        title.set_foreground(themed_brush(BrushStyle::Foreground));
        // Same title treatment as the group content header and the reference popup header.
        title.set_font_weight(crate::core::graphics::FontWeight(600));
        title.set_font_size(14.0);
        title.set_vertical_alignment(crate::core::layout::VerticalAlignment::Center);
        title.set_attached("Grid", "row", 0i32);
        title.set_attached("Grid", "column", 1i32);
        header.children().add(title.clone());

        let pin_button = action_button(ChromeIcon::Pinned, 2);
        let close_button = action_button(ChromeIcon::Close, 3);
        close_button.set_visibility(Visibility::Collapsed);
        header.children().add(pin_button.clone());
        header.children().add(close_button.clone());

        let page_host = Grid::new();
        page_host.set_attached("Grid", "row", 1i32);
        page_host.set_attached("Grid", "column", 0i32);
        body.children().add(page_host.clone());

        let resize_grip = Grid::new();
        resize_grip.set_background(Some(Color::TRANSPARENT.into()));
        resize_grip.set_hit_test_visible(true);
        resize_grip.set_visibility(Visibility::Collapsed);
        pane.children().add(resize_grip.clone());

        let open = Rc::new(RefCell::new(None));
        let open_context = Rc::new(RefCell::new(None));
        let wanted_extent = Rc::new(Cell::new(0.0));
        let current_extent = Rc::new(Cell::new(0.0));
        let extent_limit = Rc::new(Cell::new(0.0));
        let sized_for = Rc::new(Cell::new(None));
        let resize_gesture = Rc::new(Cell::new(None));
        let header_gesture = Rc::new(RefCell::new(None));
        let markers = Rc::new(RefCell::new(BTreeMap::new()));
        let pin_available = Rc::new(Cell::new(false));
        let close_available = Rc::new(Cell::new(false));
        let root_context = Rc::new(RefCell::new(RootKind::Main));

        bind_resize_handlers(
            &resize_grip,
            pane.clone(),
            backplate.clone(),
            frame.clone(),
            open_context.clone(),
            remembered_extents.clone(),
            wanted_extent.clone(),
            current_extent.clone(),
            extent_limit.clone(),
            resize_gesture.clone(),
        );
        Self {
            open,
            open_context,
            remembered_extents,
            wanted_extent,
            current_extent,
            extent_limit,
            sized_for,
            resize_gesture,
            suspended_resize: None,
            header_gesture,
            markers,
            visual,
            strips,
            panels,
            pane,
            backplate,
            dismiss_layer,
            frame,
            header,
            page_host,
            title,
            pin_button,
            close_button,
            resize_grip,
            pin_available,
            close_available,
            root_context,
        }
    }

    /// Opens the pane of an item that the model has open.
    pub(crate) fn open(
        &mut self,
        item: DockItemId,
        side: DockSide,
        surface_size: Size,
    ) -> Option<DockItemId> {
        if self.open_context.borrow().as_ref() != Some(&(item.clone(), side)) {
            // A resize belongs to the item it started on.
            self.resize_gesture.set(None);
        }
        if let Some((resized, resized_side, gesture)) = self.suspended_resize.take()
            && (&resized, resized_side) == (&item, side)
        {
            self.resize_gesture.set(Some(gesture));
        }
        self.pane_layout().configure(&item, side, surface_size);
        let previous = self.open.replace(Some(item.clone()));
        *self.open_context.borrow_mut() = Some((item.clone(), side));
        self.pane.set_visibility(Visibility::Visible);
        self.backplate.set_visibility(Visibility::Visible);
        self.dismiss_layer.set_visibility(Visibility::Visible);
        self.frame.set_visibility(Visibility::Visible);
        self.resize_grip.set_visibility(Visibility::Visible);
        previous
    }

    /// Layout extent each visible strip reserves, in `DockSide::ALL` order (Left, Top, Right,
    /// Bottom). Main content is arranged inside these insets so strips never cover it.
    pub(crate) fn strip_extents(&self) -> [f32; 4] {
        std::array::from_fn(|index| {
            if self.strips[index].visibility() == Visibility::Visible {
                AUTO_HIDE_STRIP_SIZE
            } else {
                0.0
            }
        })
    }

    /// Shares the pane's size rules with the surface, which applies them when it is arranged.
    pub(crate) fn pane_layout(&self) -> PaneLayout {
        PaneLayout {
            open_context: self.open_context.clone(),
            remembered_extents: self.remembered_extents.clone(),
            wanted_extent: self.wanted_extent.clone(),
            current_extent: self.current_extent.clone(),
            extent_limit: self.extent_limit.clone(),
            sized_for: self.sized_for.clone(),
            resize_gesture: self.resize_gesture.clone(),
            strips: self.strips.clone(),
            pane: self.pane.clone(),
            backplate: self.backplate.clone(),
            frame: self.frame.clone(),
            resize_grip: self.resize_grip.clone(),
        }
    }

    /// Closes the pane for a model update that may open the same item again. A resize in progress
    /// then goes on; [`Self::end_suspended_resize`] ends it otherwise.
    pub(crate) fn suspend(&mut self) {
        if let Some(gesture) = self.resize_gesture.take()
            && let Some((item, side)) = self.open_context.borrow().clone()
        {
            self.suspended_resize = Some((item, side, gesture));
        }
        self.close_presentation();
    }

    pub(crate) fn end_suspended_resize(&mut self) {
        self.suspended_resize = None;
    }

    pub(crate) fn close(&mut self) -> Option<DockItemId> {
        self.end_suspended_resize();
        self.close_presentation()
    }

    fn close_presentation(&mut self) -> Option<DockItemId> {
        let previous = self.open.replace(None);
        *self.open_context.borrow_mut() = None;
        self.pane.set_visibility(Visibility::Collapsed);
        self.backplate.set_visibility(Visibility::Collapsed);
        self.dismiss_layer.set_visibility(Visibility::Collapsed);
        self.frame.set_visibility(Visibility::Collapsed);
        self.pin_button.set_visibility(Visibility::Collapsed);
        self.close_button.set_visibility(Visibility::Collapsed);
        self.resize_grip.set_visibility(Visibility::Collapsed);
        self.page_host.children().clear();
        self.title.set_text("");
        self.resize_gesture.set(None);
        self.header_gesture.borrow_mut().take();
        previous
    }

    /// Closes only the current popup presentation while retaining the active header gesture so
    /// its implicit pointer capture can finish the selected Document drag.
    pub(crate) fn dismiss_for_drag(&self, item: &DockItemId) {
        if self.open.borrow().as_ref() != Some(item) {
            return;
        }
        self.open.borrow_mut().take();
        *self.open_context.borrow_mut() = None;
        self.pane.set_visibility(Visibility::Collapsed);
        self.backplate.set_visibility(Visibility::Collapsed);
        self.dismiss_layer.set_visibility(Visibility::Collapsed);
        self.frame.set_visibility(Visibility::Collapsed);
        self.pin_button.set_visibility(Visibility::Collapsed);
        self.close_button.set_visibility(Visibility::Collapsed);
        self.resize_grip.set_visibility(Visibility::Collapsed);
        self.page_host.children().clear();
        self.resize_gesture.set(None);
    }

    pub(crate) fn current(&self) -> Option<DockItemId> {
        self.open.borrow().clone()
    }

    pub(crate) fn visual(&self) -> Rc<dyn UIElementExt> {
        self.visual.clone()
    }

    pub(crate) fn drag_source_element(&self) -> Rc<dyn UIElementExt> {
        self.pane.clone()
    }

    /// The popup base fill, the pane and header backgrounds, and the header that hosts the glyphs.
    #[cfg(test)]
    pub(crate) fn chrome_for_test(&self) -> ([Option<crate::core::graphics::Brush>; 3], Rc<Grid>) {
        let fills = [
            self.backplate.fill(),
            self.pane.background(),
            self.header.background(),
        ];
        (fills, self.header.clone())
    }

    #[cfg(test)]
    pub(crate) fn pane_for_test(&self) -> Rc<Grid> {
        self.pane.clone()
    }

    #[cfg(test)]
    pub(crate) fn page_host_for_test(&self) -> Rc<Grid> {
        self.page_host.clone()
    }

    #[cfg(test)]
    pub(crate) fn pin_button_for_test(&self) -> Rc<Grid> {
        self.pin_button.clone()
    }

    #[cfg(test)]
    pub(crate) fn resize_grip_for_test(&self) -> Rc<Grid> {
        self.resize_grip.clone()
    }

    #[cfg(test)]
    pub(crate) fn marker_count_for_test(&self) -> usize {
        self.markers.borrow().len()
    }

    #[cfg(test)]
    pub(crate) fn marker_fill_for_test(
        &self,
        item: &DockItemId,
    ) -> Option<crate::core::graphics::Brush> {
        self.markers.borrow().get(item)?.marker.fill()
    }

    #[cfg(test)]
    pub(crate) fn marker_size_for_test(&self, item: &DockItemId) -> Option<Size> {
        let marker = self.markers.borrow().get(item)?.marker.clone();
        Some(Size {
            width: marker.arranged_width()?,
            height: marker.arranged_height()?,
        })
    }

    #[cfg(test)]
    pub(crate) fn remembered_extent_for_test(
        &self,
        item: &DockItemId,
        side: DockSide,
    ) -> Option<f32> {
        self.remembered_extents
            .borrow()
            .get(&(item.clone(), axis_for_side(side)))
            .copied()
    }

    pub(crate) fn render_strips(
        &self,
        titles: impl Iterator<
            Item = (
                usize,
                DockItemId,
                String,
                Option<crate::core::graphics::IconSource>,
            ),
        >,
        owner: &Weak<DockingControl>,
    ) {
        for (index, panel) in self.panels.iter().enumerate() {
            panel.clear();
            self.strips[index].set_visibility(Visibility::Collapsed);
        }
        let mut previous = std::mem::take(&mut *self.markers.borrow_mut());
        for (side, item, title, _icon) in titles {
            let Some(strip) = self.strips.get(side) else {
                continue;
            };
            let Some(panel) = self.panels.get(side) else {
                continue;
            };
            strip.set_visibility(Visibility::Visible);
            let side = DockSide::ALL[side];
            if let Some(entry) = previous.remove(&item).filter(|entry| entry.side == side) {
                entry.label.set_text(&title);
                panel.add(entry.element.clone());
                self.markers.borrow_mut().insert(item, entry);
                continue;
            }
            let (entry, marker, hovered, label) = self.make_strip_entry(&title, side);
            panel.add(entry.clone());
            self.markers.borrow_mut().insert(
                item.clone(),
                StripEntry {
                    side,
                    element: entry.clone(),
                    marker: marker.clone(),
                    hovered: hovered.clone(),
                    label: label.clone(),
                },
            );

            let weak_owner = owner.clone();
            let entry_item = item.clone();
            // WinUI.Dock's strip button: the mark and title turn to the accent color only while
            // the pointer is over (or pressing) the entry; otherwise the mark stays gray.
            let marker_enter = marker.clone();
            let label_enter = label.clone();
            let hovered_enter = hovered.clone();
            entry.register_routed_handler::<PointerEventArgs>(
                "on_pointer_entered",
                Box::new(move |_, args| {
                    if !args.handled.get() {
                        hovered_enter.set(true);
                        marker_enter.set_fill(Some(accent_brush()));
                        label_enter.set_foreground(Some(accent_brush()));
                    }
                }),
            );
            let marker_exit = marker.clone();
            let label_exit = label.clone();
            let hovered_exit = hovered.clone();
            entry.register_routed_handler::<PointerEventArgs>(
                "on_pointer_exited",
                Box::new(move |_, args| {
                    if args.handled.get() {
                        return;
                    }
                    hovered_exit.set(false);
                    marker_exit.set_fill(themed_brush(BrushStyle::Separator));
                    label_exit.set_foreground(themed_brush(BrushStyle::Foreground));
                }),
            );
            let clicked = entry_item.clone();
            let target = move || Some(clicked.clone());
            on_click(&entry, target, move |entry_item| {
                let owner: Option<Rc<DockingControl>> = weak_owner.upgrade();
                if let Some(owner) = owner {
                    owner.handle_auto_hide_open(entry_item);
                }
            });
        }
    }

    fn make_strip_entry(
        &self,
        label: &str,
        side: DockSide,
    ) -> (Rc<Grid>, Rc<Rectangle>, Rc<Cell<bool>>, Rc<TextBlock>) {
        let text = TextBlock::new();
        text.set_text(label);
        text.set_foreground(themed_brush(BrushStyle::Foreground));
        // The label measures the title during normal layout and arranges it at the title length,
        // at least one entry height.
        text.set_min_width(AUTO_HIDE_ENTRY_HEIGHT);
        text.set_horizontal_alignment(HorizontalAlignment::Stretch);
        text.set_vertical_alignment(VerticalAlignment::Stretch);
        let vertical = matches!(side, DockSide::Left | DockSide::Right);
        let entry = Grid::new();
        entry.set_background(Some(Color::TRANSPARENT.into()));
        entry.set_hit_test_visible(true);
        if vertical {
            entry.set_width(AUTO_HIDE_STRIP_SIZE);
            text.set_visual_transform(VisualTransform::new(
                Vector { x: 0.0, y: 0.0 },
                1.0,
                // Both side rails read top to bottom, like WinUI.Dock's vertical strips.
                FRAC_PI_2,
            ));
            text.set_transform_origin(UnitPoint::CENTER);
        } else {
            entry.set_height(AUTO_HIDE_STRIP_SIZE);
        }
        let label = text.clone();
        entry
            .children()
            .add(StripEntryLabel::new_label(text, vertical));
        // The mark sits on the strip's outer edge, spans the title length and is always shown,
        // like the reference.
        let marker = Rectangle::new();
        marker.set_fill(themed_brush(BrushStyle::Separator));
        marker.set_hit_test_visible(false);
        if vertical {
            marker.set_width(AUTO_HIDE_MARKER_SIZE);
            marker.set_vertical_alignment(VerticalAlignment::Stretch);
        } else {
            marker.set_height(AUTO_HIDE_MARKER_SIZE);
            marker.set_horizontal_alignment(HorizontalAlignment::Stretch);
        }
        match side {
            DockSide::Left => marker.set_horizontal_alignment(HorizontalAlignment::Left),
            DockSide::Right => marker.set_horizontal_alignment(HorizontalAlignment::Right),
            DockSide::Top => marker.set_vertical_alignment(VerticalAlignment::Top),
            DockSide::Bottom => marker.set_vertical_alignment(VerticalAlignment::Bottom),
        }
        entry.children().add(marker.clone());
        (entry, marker, Rc::new(Cell::new(false)), label)
    }

    pub(crate) fn present_open_item(
        &self,
        wrapper: Option<Rc<elwindui_custom_controls::CustomTabViewItem>>,
        title: &str,
        can_pin: bool,
        can_close: bool,
    ) {
        self.page_host.children().clear();
        if let Some(wrapper) = wrapper {
            // Auto-hide items are not represented by a tab presenter while hidden. Adopt only the
            // retained page content; the popup's 40 px header remains a Document-level operation
            // area and routes drag gestures through the same tab threshold/coordinator.
            wrapper.__prepare_template_presentation();
            if let Some(content) = wrapper.__content_opt() {
                self.page_host.children().add(content);
            }
        }
        self.title.set_text(title);
        self.pin_available.set(can_pin);
        self.close_available.set(can_close);
        self.pin_button.set_visibility(if can_pin {
            Visibility::Visible
        } else {
            Visibility::Collapsed
        });
        self.close_button.set_visibility(if can_close {
            Visibility::Visible
        } else {
            Visibility::Collapsed
        });
        self.show_pane();
    }

    pub(crate) fn bind_handlers(&self, owner: &Weak<DockingControl>, root: RootKind) {
        *self.root_context.borrow_mut() = root.clone();
        bind_document_header_drag(
            &self.header,
            &self.header_gesture,
            &self.open_context,
            owner,
        );
        let weak_owner = owner.clone();
        let root_context = self.root_context.clone();
        on_click(&self.pin_button, self.shown_item(), move |_| {
            let owner: Option<Rc<DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_pin_gesture(root_context.borrow().clone());
            }
        });
        let weak_owner = owner.clone();
        on_click(&self.close_button, self.shown_item(), move |item| {
            let owner: Option<Rc<DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_auto_hide_close(item);
            }
        });
    }

    /// Reads the item that the pane shows, for a handler that must not own the overlay.
    fn shown_item(&self) -> impl Fn() -> Option<DockItemId> + 'static {
        let open_context = self.open_context.clone();
        move || open_context.borrow().as_ref().map(|(item, _)| item.clone())
    }

    pub(crate) fn bind_light_dismiss(&self, surface_root: &Rc<Grid>, owner: &Weak<DockingControl>) {
        let weak_owner = owner.clone();
        let open = self.open.clone();
        let open_context = self.open_context.clone();
        let pane = self.pane.clone();
        let backplate = self.backplate.clone();
        let dismiss_layer = self.dismiss_layer.clone();
        let frame = self.frame.clone();
        let page_host = self.page_host.clone();
        let pin_button = self.pin_button.clone();
        let close_button = self.close_button.clone();
        let resize_grip = self.resize_grip.clone();
        let markers = self.markers.clone();
        let resize_gesture = self.resize_gesture.clone();
        let header_gesture = self.header_gesture.clone();
        // A press that reaches the surface through the pane is no press outside it, wherever the
        // pointer is: while a button is held, the pressed element gets the next one.
        let pressed_inside = Rc::new(Cell::new(false));
        let pressed = pressed_inside.clone();
        self.pane
            .register_routed_handler_handled_too::<PointerEventArgs>(
                "on_pointer_pressed",
                Box::new(move |_, _| pressed.set(true)),
            );
        surface_root.register_routed_handler_handled_too::<PointerEventArgs>(
            "on_pointer_pressed",
            Box::new(move |event, args| {
                if pressed_inside.take() || args.handled.get() || open.borrow().is_none() {
                    return;
                }
                // A pane with pending layout has no bounds and would count as pressed outside.
                pane.flush_interactive_relayout();
                if element_contains(pane.as_ref(), event.position) {
                    return;
                }
                let dismissed_item = dismiss_shared(
                    &open,
                    &open_context,
                    &pane,
                    &backplate,
                    &dismiss_layer,
                    &frame,
                    &page_host,
                    &pin_button,
                    &close_button,
                    &resize_grip,
                    &markers,
                    &resize_gesture,
                    &header_gesture,
                );
                notify_dismissed(&weak_owner, dismissed_item);
            }),
        );

        let weak_owner = owner.clone();
        let open = self.open.clone();
        let open_context = self.open_context.clone();
        let pane = self.pane.clone();
        let backplate = self.backplate.clone();
        let dismiss_layer = self.dismiss_layer.clone();
        let frame = self.frame.clone();
        let page_host = self.page_host.clone();
        let pin_button = self.pin_button.clone();
        let close_button = self.close_button.clone();
        let resize_grip = self.resize_grip.clone();
        let markers = self.markers.clone();
        let resize_gesture = self.resize_gesture.clone();
        let header_gesture = self.header_gesture.clone();
        surface_root.register_routed_handler::<KeyEventArgs>(
            "on_key_down",
            Box::new(move |event, args| {
                if args.handled.get() || event.key != Key::Escape || open.borrow().is_none() {
                    return;
                }
                let dismissed_item = dismiss_shared(
                    &open,
                    &open_context,
                    &pane,
                    &backplate,
                    &dismiss_layer,
                    &frame,
                    &page_host,
                    &pin_button,
                    &close_button,
                    &resize_grip,
                    &markers,
                    &resize_gesture,
                    &header_gesture,
                );
                notify_dismissed(&weak_owner, dismissed_item);
                args.handled.set(true);
            }),
        );
    }

    pub(crate) fn set_root(&self, root: RootKind) {
        *self.root_context.borrow_mut() = root;
    }

    pub(crate) fn show_pane(&self) {
        self.pane.set_visibility(Visibility::Visible);
        self.backplate.set_visibility(Visibility::Visible);
        self.dismiss_layer.set_visibility(Visibility::Visible);
        self.frame.set_visibility(Visibility::Visible);
        self.resize_grip.set_visibility(Visibility::Visible);
        self.pin_button.set_visibility(if self.pin_available.get() {
            Visibility::Visible
        } else {
            Visibility::Collapsed
        });
        self.close_button
            .set_visibility(if self.close_available.get() {
                Visibility::Visible
            } else {
                Visibility::Collapsed
            });
    }

    /// Appearance-only refresh (Issue #370): the caller has checked that the chrome follows the
    /// platform appearance. Repaints the popup brushes and glyphs in place.
    pub(crate) fn refresh_appearance(&self) {
        self.backplate.set_fill(Some(popup_base_brush()));
        self.pane.set_background(Some(dock_fill_brush()));
        self.header.set_background(Some(dock_fill_brush()));
        super::support::repaint_hosted_icon(&self.pin_button, ChromeIcon::Pinned);
        super::support::repaint_hosted_icon(&self.close_button, ChromeIcon::Close);
    }

    pub(crate) fn refresh_theme(&self) {
        self.backplate.set_fill(Some(popup_base_brush()));
        self.pane.set_background(Some(dock_fill_brush()));
        self.frame.set_stroke(Some(accent_brush()));
        self.header.set_background(Some(dock_fill_brush()));
        self.title
            .set_foreground(themed_brush(BrushStyle::Foreground));
        self.pin_button.children().clear();
        self.pin_button.children().add(chrome_icon(
            ChromeIcon::Pinned,
            themed_brush(BrushStyle::Foreground),
        ));
        self.close_button.children().clear();
        self.close_button.children().add(chrome_icon(
            ChromeIcon::Close,
            themed_brush(BrushStyle::Foreground),
        ));
        for StripEntry {
            marker,
            hovered,
            label,
            ..
        } in self.markers.borrow().values()
        {
            marker.set_fill(if hovered.get() {
                Some(accent_brush())
            } else {
                themed_brush(BrushStyle::Separator)
            });
            label.set_foreground(if hovered.get() {
                Some(accent_brush())
            } else {
                themed_brush(BrushStyle::Foreground)
            });
        }
    }
}

fn action_button(icon: ChromeIcon, column: i32) -> Rc<Grid> {
    let button = Grid::new();
    button.set_background(Some(Color::TRANSPARENT.into()));
    // Reference pane buttons are 28x28 (padding 8 around a 12-pixel glyph); star tracks center
    // the 16-pixel glyph box inside.
    button.set_min_width(28.0);
    button.set_max_width(28.0);
    button.set_min_height(28.0);
    button.set_max_height(28.0);
    button.set_rows(vec![GridLength::Star(1.0)]);
    button.set_columns(vec![GridLength::Star(1.0)]);
    button.set_horizontal_alignment(HorizontalAlignment::Center);
    button.set_vertical_alignment(VerticalAlignment::Center);
    button.set_attached("Grid", "row", 0i32);
    button.set_attached("Grid", "column", column);
    button
        .children()
        .add(chrome_icon(icon, themed_brush(BrushStyle::Foreground)));
    button
}

fn bind_resize_handlers(
    grip: &Rc<Grid>,
    pane: Rc<Grid>,
    backplate: Rc<Rectangle>,
    frame: Rc<Rectangle>,
    context: Rc<RefCell<Option<(DockItemId, DockSide)>>>,
    remembered: Rc<RefCell<BTreeMap<(DockItemId, ExtentAxis), f32>>>,
    wanted: Rc<Cell<f32>>,
    current: Rc<Cell<f32>>,
    limit: Rc<Cell<f32>>,
    gesture: Rc<Cell<Option<ResizeGesture>>>,
) {
    let context_press = context.clone();
    let gesture_press = gesture.clone();
    let current_press = current.clone();
    grip.register_routed_handler::<PointerEventArgs>(
        "on_pointer_pressed",
        Box::new(move |event, args| {
            if args.handled.get() {
                return;
            }
            if gesture_press.get().is_some() {
                // No button starts another resize, and none is a press outside the pane, wherever
                // the pointer is.
                args.handled.set(true);
                return;
            }
            if event.button != Some(MouseButton::Left) {
                return;
            }
            let Some(side) = context_press.borrow().as_ref().map(|(_, side)| *side) else {
                return;
            };
            gesture_press.set(Some(ResizeGesture {
                start: event.position,
                initial: current_press.get(),
                side,
                dragged: None,
            }));
            args.handled.set(true);
        }),
    );

    // The grip belongs to the pane. Holding its parent strongly from a grip callback
    // would keep the entire popup and its remembered extents alive after teardown.
    let pane = Rc::downgrade(&pane);
    let limit_show = limit.clone();
    let show = Rc::new(move |side: DockSide, extent: f32| {
        let extent = extent.clamp(1.0, limit_show.get().max(1.0));
        current.set(extent);
        if let Some(pane) = pane.upgrade() {
            set_pane_extent(&pane, &backplate, &frame, side, extent);
        }
    });

    let gesture_move = gesture.clone();
    let show_move = show.clone();
    grip.register_routed_handler::<PointerEventArgs>(
        "on_pointer_moved",
        Box::new(move |event, args| {
            if args.handled.get() {
                return;
            }
            let Some(mut gesture) = gesture_move.get() else {
                return;
            };
            args.handled.set(true);
            gesture.drag_to(event.position);
            gesture_move.set(Some(gesture));
            if let Some(extent) = gesture.dragged {
                show_move(gesture.side, extent);
            }
        }),
    );

    let gesture_release = gesture.clone();
    let wanted_release = wanted.clone();
    let show_release = show.clone();
    grip.register_routed_handler::<PointerEventArgs>(
        "on_pointer_released",
        Box::new(move |event, args| {
            if event.button != Some(MouseButton::Left) {
                return;
            }
            if let Some(mut gesture) = gesture_release.take() {
                gesture.drag_to(event.position);
                if let Some(extent) = gesture.chosen(wanted_release.get(), limit.get().max(1.0))
                    && let Some((item, _)) = context.borrow().as_ref()
                {
                    wanted_release.set(extent);
                    remembered
                        .borrow_mut()
                        .insert((item.clone(), axis_for_side(gesture.side)), extent);
                }
                show_release(gesture.side, wanted_release.get());
                args.handled.set(true);
            }
        }),
    );

    grip.register_routed_handler::<PointerEventArgs>(
        "on_pointer_canceled",
        Box::new(move |_, args| {
            if let Some(gesture) = gesture.take() {
                show(gesture.side, wanted.get());
                args.handled.set(true);
            }
        }),
    );
}

fn set_pane_extent(
    pane: &Grid,
    backplate: &Rectangle,
    frame: &Rectangle,
    side: DockSide,
    extent: f32,
) {
    match axis_for_side(side) {
        ExtentAxis::Horizontal => {
            pane.set_min_width(extent);
            pane.set_max_width(extent);
            backplate.set_min_width(extent);
            backplate.set_max_width(extent);
            frame.set_min_width(extent);
            frame.set_max_width(extent);
        }
        ExtentAxis::Vertical => {
            pane.set_min_height(extent);
            pane.set_max_height(extent);
            backplate.set_min_height(extent);
            backplate.set_max_height(extent);
            frame.set_min_height(extent);
            frame.set_max_height(extent);
        }
    }
}

/// Calls `click` with the item `target` names when the left button is pressed and released on
/// `element`. Releasing elsewhere takes the press back, as on a WinUI Button. So does another item
/// taking the button over in between: one button serves every item its pane or header shows.
pub(super) fn on_click(
    element: &Rc<Grid>,
    target: impl Fn() -> Option<DockItemId> + 'static,
    click: impl Fn(DockItemId) + 'static,
) {
    let pressed = Rc::new(RefCell::new(None::<DockItemId>));
    let target = Rc::new(target);
    let press = pressed.clone();
    let press_target = target.clone();
    element.register_routed_handler::<PointerEventArgs>(
        "on_pointer_pressed",
        Box::new(move |event, args| {
            if event.button == Some(MouseButton::Left) {
                *press.borrow_mut() = press_target();
                args.handled.set(true);
            }
        }),
    );
    let cancel = pressed.clone();
    element.register_routed_handler::<PointerEventArgs>(
        "on_pointer_canceled",
        Box::new(move |_, _| *cancel.borrow_mut() = None),
    );
    let weak = Rc::downgrade(element);
    element.register_routed_handler::<PointerEventArgs>(
        "on_pointer_released",
        Box::new(move |event, args| {
            if event.button != Some(MouseButton::Left) {
                return;
            }
            args.handled.set(true);
            let element: Option<Rc<Grid>> = weak.upgrade();
            let Some((element, item)) = element.zip(pressed.take()) else {
                return;
            };
            let element: Rc<dyn UIElementExt> = element;
            element.flush_interactive_relayout();
            let point = event.position;
            if target().as_ref() != Some(&item) {
                return;
            }
            if super::surface_registry::SurfaceRegistry::bounds_in_host_root(&element).is_some_and(
                |bounds| {
                    point.x >= bounds.x
                        && point.y >= bounds.y
                        && point.x < bounds.x + bounds.width
                        && point.y < bounds.y + bounds.height
                },
            ) {
                click(item);
            }
        }),
    );
}

fn bind_document_header_drag(
    header: &Rc<Grid>,
    state: &Rc<RefCell<Option<HeaderDragGesture>>>,
    context: &Rc<RefCell<Option<(DockItemId, DockSide)>>>,
    owner: &Weak<DockingControl>,
) {
    let state_press = state.clone();
    let open_context = context.clone();
    let press_owner = owner.clone();
    header.register_routed_handler::<PointerEventArgs>(
        "on_pointer_pressed",
        Box::new(move |event, args| {
            if args.handled.get() || event.button != Some(MouseButton::Left) {
                return;
            }
            // The release of the last drag never came, or another finger went down.
            let running = state_press.borrow_mut().take();
            if let Some(gesture) = running.filter(|gesture| gesture.dragging) {
                let owner: Option<Rc<DockingControl>> = press_owner.upgrade();
                if let Some(owner) = owner {
                    owner.handle_auto_hide_drag_completed(gesture.item, *event, true);
                }
                args.handled.set(true);
                return;
            }
            if let Some((item, _)) = open_context.borrow().as_ref() {
                *state_press.borrow_mut() = Some(HeaderDragGesture {
                    item: item.clone(),
                    press_position: event.position,
                    press_screen_position: event.screen_position,
                    last_position: event.position,
                    last_screen_position: event.screen_position,
                    dragging: false,
                });
            }
        }),
    );
    let state_move = state.clone();
    let weak_owner = owner.clone();
    header.register_routed_handler::<PointerEventArgs>(
        "on_pointer_moved",
        Box::new(move |event, args| {
            if args.handled.get() {
                return;
            }
            let Some(mut gesture) = state_move.borrow().clone() else {
                return;
            };
            gesture.last_position = event.position;
            gesture.last_screen_position = event.screen_position;
            let dx = event.position.x - gesture.press_position.x;
            let dy = event.position.y - gesture.press_position.y;
            if !gesture.dragging && dx.mul_add(dx, dy * dy).sqrt() < 4.0 {
                state_move.replace(Some(gesture));
                return;
            }
            let owner: Option<Rc<DockingControl>> = weak_owner.upgrade();
            let Some(owner) = owner else {
                state_move.replace(None);
                return;
            };
            if !gesture.dragging {
                gesture.dragging = true;
                owner.handle_auto_hide_drag_started(
                    gesture.item.clone(),
                    PointerEventArgs {
                        position: gesture.press_position,
                        screen_position: gesture.press_screen_position,
                        button: Some(MouseButton::Left),
                        modifiers: event.modifiers,
                    },
                );
            }
            state_move.replace(Some(gesture.clone()));
            owner.handle_auto_hide_drag_moved(gesture.item, *event);
            args.handled.set(true);
        }),
    );
    let state_release = state.clone();
    let weak_owner = owner.clone();
    header.register_routed_handler::<PointerEventArgs>(
        "on_pointer_released",
        Box::new(move |event, args| {
            if event.button != Some(MouseButton::Left) {
                return;
            }
            let Some(gesture) = state_release.borrow_mut().take() else {
                return;
            };
            if gesture.dragging {
                let owner: Option<Rc<DockingControl>> = weak_owner.upgrade();
                if let Some(owner) = owner {
                    owner.handle_auto_hide_drag_completed(gesture.item, *event, false);
                }
                args.handled.set(true);
            }
        }),
    );
    let state_cancel = state.clone();
    let weak_owner = owner.clone();
    header.register_routed_handler::<PointerEventArgs>(
        "on_pointer_canceled",
        Box::new(move |event, args| {
            let Some(gesture) = state_cancel.borrow_mut().take() else {
                return;
            };
            if gesture.dragging {
                let owner: Option<Rc<DockingControl>> = weak_owner.upgrade();
                if let Some(owner) = owner {
                    owner.handle_auto_hide_drag_completed(gesture.item, *event, true);
                }
                args.handled.set(true);
            }
        }),
    );
}

fn dismiss_shared(
    open: &Rc<RefCell<Option<DockItemId>>>,
    open_context: &Rc<RefCell<Option<(DockItemId, DockSide)>>>,
    pane: &Rc<Grid>,
    backplate: &Rc<Rectangle>,
    dismiss_layer: &Rc<Grid>,
    frame: &Rc<Rectangle>,
    page_host: &Rc<Grid>,
    pin_button: &Rc<Grid>,
    close_button: &Rc<Grid>,
    resize_grip: &Rc<Grid>,
    markers: &Rc<RefCell<BTreeMap<DockItemId, StripEntry>>>,
    resize_gesture: &Rc<Cell<Option<ResizeGesture>>>,
    header_gesture: &Rc<RefCell<Option<HeaderDragGesture>>>,
) -> Option<DockItemId> {
    let previous = open.borrow_mut().take();
    *open_context.borrow_mut() = None;
    pane.set_visibility(Visibility::Collapsed);
    backplate.set_visibility(Visibility::Collapsed);
    dismiss_layer.set_visibility(Visibility::Collapsed);
    frame.set_visibility(Visibility::Collapsed);
    pin_button.set_visibility(Visibility::Collapsed);
    close_button.set_visibility(Visibility::Collapsed);
    resize_grip.set_visibility(Visibility::Collapsed);
    page_host.children().clear();
    for StripEntry {
        marker,
        hovered,
        label,
        ..
    } in markers.borrow().values()
    {
        hovered.set(false);
        marker.set_fill(themed_brush(BrushStyle::Separator));
        label.set_foreground(themed_brush(BrushStyle::Foreground));
    }
    resize_gesture.set(None);
    header_gesture.borrow_mut().take();
    previous
}

/// A light dismissal releases the dismissed item's active state through the model
/// (`docking_spec.md`), committed from the routed handler like the pane's pin/close actions.
fn notify_dismissed(owner: &Weak<DockingControl>, item: Option<DockItemId>) {
    let owner: Option<Rc<DockingControl>> = owner.upgrade();
    let (Some(owner), Some(item)) = (owner, item) else {
        return;
    };
    owner.handle_auto_hide_dismissed(item);
}

fn axis_for_side(side: DockSide) -> ExtentAxis {
    match side {
        DockSide::Left | DockSide::Right => ExtentAxis::Horizontal,
        DockSide::Top | DockSide::Bottom => ExtentAxis::Vertical,
    }
}

fn element_contains(element: &dyn UIElementExt, point: Point) -> bool {
    let mut offset = element
        .arranged_offset()
        .unwrap_or(Point { x: 0.0, y: 0.0 });
    let mut parent = element.visual_parent();
    while let Some(element) = parent {
        let child_offset = element
            .arranged_offset()
            .unwrap_or(Point { x: 0.0, y: 0.0 });
        offset.x += child_offset.x;
        offset.y += child_offset.y;
        parent = element.visual_parent();
    }
    let width = element.arranged_width().unwrap_or(0.0);
    let height = element.arranged_height().unwrap_or(0.0);
    point.x >= offset.x
        && point.y >= offset.y
        && point.x < offset.x + width
        && point.y < offset.y + height
}

impl Default for AutoHideOverlay {
    fn default() -> Self {
        Self::new()
    }
}
