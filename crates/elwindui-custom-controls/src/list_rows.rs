//! The private visual pieces of [`CustomListView`](crate::CustomListView) (Issue #416): one row's
//! container, the clipping viewport that owns the rows, and the scrollbar.

use super::CustomListView;
use super::core::base::{CornerRadius, Point, Rect, Size};
use super::core::graphics::{Brush, Color, RenderContext};
use super::core::input::{MouseButton, PointerEventArgs, RoutedEventArgs, TappedEventArgs};
use super::core::theme::{BrushStyle, ResolvedValue};
use super::core::ui::{UIElement, UIElementExt};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Space between a row's edge and its content.
const ROW_PADDING_X: f32 = 12.0;
const ROW_PADDING_Y: f32 = 8.0;
/// The hover / selection surface is inset from the row, as in WinUI's `ListViewItem`.
const SURFACE_INSET_X: f32 = 4.0;
const SURFACE_INSET_Y: f32 = 2.0;
const SURFACE_RADIUS: f32 = 4.0;
const ACCENT_WIDTH: f32 = 3.0;
const ACCENT_HEIGHT: f32 = 16.0;
/// Width of the strip the scrollbar takes pointer input in, and of the thumb it draws.
pub(crate) const SCROLL_BAR_WIDTH: f32 = 12.0;
const THUMB_WIDTH: f32 = 4.0;
const THUMB_ACTIVE_WIDTH: f32 = 8.0;

fn solid(color: Color) -> Brush {
    Brush::Solid(color)
}

fn palette_is_dark() -> bool {
    super::support::native_tab_dark(BrushStyle::Foreground)
}

/// What a row shows besides its content.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RowPresentation {
    pub(crate) index: usize,
    pub(crate) selected: bool,
    pub(crate) focus_ring: bool,
    pub(crate) separator: bool,
}

/// One row: the element an item built, padded, over the hover / selection surface.
#[elwindui::class(inherits = elwindui::ui::UIElement)]
pub(crate) struct ListRow {
    list: RefCell<Weak<CustomListView>>,
    content: RefCell<Option<Rc<dyn UIElementExt>>>,
    presentation: Cell<RowPresentation>,
    hovered: Cell<bool>,
    pressed: Cell<bool>,
}

#[elwindui::class]
impl ListRow {
    fn construct() -> Self {
        Self {
            base: UIElement::construct(),
            list: RefCell::new(Weak::<CustomListView>::new()),
            content: RefCell::new(None),
            presentation: Cell::new(RowPresentation::default()),
            hovered: Cell::new(false),
            pressed: Cell::new(false),
        }
    }

    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let Some(content) = self.content.borrow().clone() else {
            return Size {
                width: 0.0,
                height: if available.height.is_finite() {
                    available.height
                } else {
                    2.0 * ROW_PADDING_Y
                },
            };
        };
        content.measure(Size {
            width: (available.width - 2.0 * ROW_PADDING_X).max(0.0),
            height: available.height,
        });
        let desired = content.measured_size().unwrap_or_default();
        Size {
            width: desired.width + 2.0 * ROW_PADDING_X,
            height: if available.height.is_finite() {
                available.height
            } else {
                desired.height + 2.0 * ROW_PADDING_Y
            },
        }
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        let content = self.content.borrow().clone();
        if let Some(content) = content {
            let height = content
                .measured_size()
                .map_or(0.0, |size| size.height)
                .min(final_size.height);
            content.arrange(Rect {
                x: ROW_PADDING_X,
                y: (final_size.height - height) / 2.0,
                width: (final_size.width - 2.0 * ROW_PADDING_X).max(0.0),
                height,
            });
        }
        final_size
    }

    #[overrides]
    fn render(&self, context: &mut RenderContext<'_>) {
        let width = self.arranged_width().unwrap_or(0.0);
        let height = self.arranged_height().unwrap_or(0.0);
        let presentation = self.presentation.get();
        let dark = palette_is_dark();
        let surface = Rect {
            x: SURFACE_INSET_X,
            y: SURFACE_INSET_Y,
            width: (width - 2.0 * SURFACE_INSET_X).max(0.0),
            height: (height - 2.0 * SURFACE_INSET_Y).max(0.0),
        };
        // WinUI ListViewItem: subtle secondary fill for hover and selection, subtle tertiary for
        // pressed and for a hovered selected row.
        let hovered = self.hovered.get();
        let pressed = self.pressed.get();
        if hovered || pressed || presentation.selected {
            let strong = !pressed && hovered != presentation.selected;
            let color = match (dark, strong) {
                (true, true) => Color::rgba(255, 255, 255, 0x0f),
                (true, false) => Color::rgba(255, 255, 255, 0x0a),
                (false, true) => Color::rgba(0, 0, 0, 0x09),
                (false, false) => Color::rgba(0, 0, 0, 0x06),
            };
            context.fill_rounded_rect(
                surface,
                CornerRadius::uniform(SURFACE_RADIUS),
                &solid(color),
            );
        }
        let environment = self.effective_environment();
        if presentation.selected
            && let ResolvedValue::Value(accent) =
                super::support::accent_style().resolve(&environment)
        {
            let bar = ACCENT_HEIGHT.min(surface.height);
            context.fill_rounded_rect(
                Rect {
                    x: SURFACE_INSET_X,
                    y: (height - bar) / 2.0,
                    width: ACCENT_WIDTH,
                    height: bar,
                },
                CornerRadius::uniform(ACCENT_WIDTH / 2.0),
                &accent,
            );
        }
        if presentation.separator {
            let line = match BrushStyle::Separator.resolve(&environment) {
                ResolvedValue::Value(brush) => brush,
                ResolvedValue::PlatformDefault if dark => solid(Color::rgba(255, 255, 255, 0x15)),
                ResolvedValue::PlatformDefault => solid(Color::rgba(0, 0, 0, 0x0f)),
            };
            context.fill_rounded_rect(
                Rect {
                    x: ROW_PADDING_X,
                    y: height - 1.0,
                    width: (width - 2.0 * ROW_PADDING_X).max(0.0),
                    height: 1.0,
                },
                CornerRadius::uniform(0.0),
                &line,
            );
        }
        if presentation.focus_ring {
            // Around the surface, so that the accent bar stays visible.
            context.stroke_rounded_rect(
                Rect {
                    x: surface.x - 2.0,
                    y: surface.y - 1.0,
                    width: surface.width + 4.0,
                    height: surface.height + 2.0,
                },
                CornerRadius::uniform(SURFACE_RADIUS),
                &super::support::chrome_glyph_brush(dark),
                &super::core::graphics::StrokeStyle {
                    width: 2.0,
                    ..Default::default()
                },
            );
        }
    }

    /// A list item named by the text it shows, unless the content exposes nothing.
    #[overrides]
    fn accessibility_intrinsic_semantics(
        &self,
    ) -> Option<super::core::accessibility::AccessibilitySemantics> {
        use super::core::accessibility::{
            AccessibilityActionKind, AccessibilityRole, AccessibilitySemantics,
        };
        let mut semantics = AccessibilitySemantics::new(AccessibilityRole::ListItem);
        let mut labels = Vec::new();
        if let Some(content) = self.content.borrow().clone() {
            collect_labels(&content, &mut labels);
        }
        semantics.label = (!labels.is_empty()).then(|| labels.join(", "));
        semantics.actions = vec![AccessibilityActionKind::Activate];
        let selectable = self
            .list
            .borrow()
            .upgrade()
            .is_some_and(|list| list.is_selectable());
        if selectable {
            semantics.state.selected = Some(self.presentation.get().selected);
            semantics.actions.push(AccessibilityActionKind::Select);
        }
        Some(semantics)
    }

    #[overrides]
    fn perform_accessibility_action(
        &self,
        action: super::core::accessibility::AccessibilityAction,
    ) -> bool {
        use super::core::accessibility::AccessibilityAction;
        let Some(list) = self.list.borrow().upgrade() else {
            return false;
        };
        let Some(index) = list.number_of(self) else {
            return false;
        };
        match action {
            AccessibilityAction::Activate => list.activate_row(index),
            AccessibilityAction::Select if list.is_selectable() => list.select_realized_row(index),
            _ => false,
        }
    }

    /// Binds the row to its list and wires pointer input.
    #[inherent]
    pub(crate) fn attach(self: &Rc<Self>, list: &Rc<CustomListView>) {
        *self.list.borrow_mut() = Rc::downgrade(list);
        *self.as_ui_element().parent.borrow_mut() =
            Some(Rc::downgrade(&(list.clone() as Rc<dyn UIElementExt>)));
        for (name, hovered) in [("on_pointer_entered", true), ("on_pointer_exited", false)] {
            let weak = Rc::downgrade(self);
            self.register_routed_handler::<PointerEventArgs>(
                name,
                Box::new(move |_, _| {
                    if let Some(row) = weak.upgrade()
                        && row.hovered.replace(hovered) != hovered
                    {
                        row.invalidate_render();
                    }
                }),
            );
        }
        for (name, pressed) in [
            ("on_pointer_pressed", true),
            ("on_pointer_released", false),
            ("on_pointer_canceled", false),
        ] {
            let weak = Rc::downgrade(self);
            self.register_routed_handler::<PointerEventArgs>(
                name,
                Box::new(move |event, _| {
                    if name != "on_pointer_canceled" && event.button != Some(MouseButton::Left) {
                        return;
                    }
                    if let Some(row) = weak.upgrade()
                        && row.pressed.replace(pressed) != pressed
                    {
                        row.invalidate_render();
                    }
                }),
            );
        }
        let weak = Rc::downgrade(self);
        self.register_routed_handler::<TappedEventArgs>(
            "on_tapped",
            Box::new(move |_, routed: &RoutedEventArgs| {
                let Some(row) = weak.upgrade() else { return };
                let list = row.list.borrow().upgrade();
                if let Some(list) = list
                    && !routed.handled.get()
                {
                    routed.handled.set(true);
                    if let Some(index) = list.number_of(&row) {
                        list.activate_row(index);
                    }
                }
            }),
        );
    }

    /// Places `content` in the row. Call after the row itself is in the tree, so the content is
    /// mounted with the environment it will live in.
    #[inherent]
    pub(crate) fn set_content(self: &Rc<Self>, content: Rc<dyn UIElementExt>) {
        *content.as_ui_element().parent.borrow_mut() =
            Some(Rc::downgrade(&(self.clone() as Rc<dyn UIElementExt>)));
        *self.content.borrow_mut() = Some(content.clone());
        self.as_ui_element().visual_collection.add(content);
    }

    #[inherent]
    pub(crate) fn set_presentation(&self, presentation: RowPresentation) {
        let previous = self.presentation.replace(presentation);
        if previous == presentation {
            return;
        }
        if (RowPresentation {
            index: presentation.index,
            ..previous
        }) != presentation
        {
            self.invalidate_render();
        }
        if previous.selected != presentation.selected {
            self.request_accessibility_update();
        }
    }
}

/// The accessible names below `node`, outermost first.
fn collect_labels(node: &Rc<dyn UIElementExt>, labels: &mut Vec<String>) {
    if node.accessibility_hidden() {
        return;
    }
    let label = node
        .accessibility_semantics()
        .and_then(|semantics| semantics.label)
        .filter(|label| !label.is_empty());
    match label {
        Some(label) => labels.push(label),
        None => {
            for child in node.visual_children() {
                collect_labels(&child, labels);
            }
        }
    }
}

/// Owns the realized rows and the scrollbar, clips them, and lays them out for the list.
#[elwindui::class(inherits = elwindui::ui::UIElement)]
pub(crate) struct ListViewport {
    list: RefCell<Weak<CustomListView>>,
}

#[elwindui::class]
impl ListViewport {
    fn construct() -> Self {
        Self {
            base: UIElement::construct(),
            list: RefCell::new(Weak::<CustomListView>::new()),
        }
    }

    #[inherent]
    pub(crate) fn set_list(&self, list: Weak<CustomListView>) {
        *self.list.borrow_mut() = list;
    }

    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let list = self.list.borrow().upgrade();
        list.map_or_else(Size::default, |list| list.measure_rows(available))
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        let list = self.list.borrow().upgrade();
        if let Some(list) = list {
            list.arrange_rows(final_size);
        }
        final_size
    }
}

#[derive(Clone, Copy)]
struct ThumbDrag {
    pointer: f32,
    offset: f32,
}

/// The overlay scrollbar shown while the rows overflow.
#[elwindui::class(inherits = elwindui::ui::UIElement)]
pub(crate) struct ListScrollBar {
    list: RefCell<Weak<CustomListView>>,
    hovered: Cell<bool>,
    drag: Cell<Option<ThumbDrag>>,
}

#[elwindui::class]
impl ListScrollBar {
    fn construct() -> Self {
        Self {
            base: UIElement::construct(),
            list: RefCell::new(Weak::<CustomListView>::new()),
            hovered: Cell::new(false),
            drag: Cell::new(None),
        }
    }

    #[overrides]
    fn render(&self, context: &mut RenderContext<'_>) {
        let height = self.arranged_height().unwrap_or(0.0);
        let Some((top, length)) = self
            .list
            .borrow()
            .upgrade()
            .and_then(|list| list.scroll_thumb(height))
        else {
            return;
        };
        let active = self.hovered.get() || self.drag.get().is_some();
        let width = if active {
            THUMB_ACTIVE_WIDTH
        } else {
            THUMB_WIDTH
        };
        // WinUI control-strong fill.
        let color = if palette_is_dark() {
            Color::rgba(255, 255, 255, 0x8b)
        } else {
            Color::rgba(0, 0, 0, 0x72)
        };
        context.fill_rounded_rect(
            Rect {
                x: SCROLL_BAR_WIDTH - width - 2.0,
                y: top,
                width,
                height: length,
            },
            CornerRadius::uniform(width / 2.0),
            &solid(color),
        );
    }

    #[inherent]
    pub(crate) fn attach(self: &Rc<Self>, list: Weak<CustomListView>) {
        *self.list.borrow_mut() = list;
        for (name, hovered) in [("on_pointer_entered", true), ("on_pointer_exited", false)] {
            let weak = Rc::downgrade(self);
            self.register_routed_handler::<PointerEventArgs>(
                name,
                Box::new(move |_, _| {
                    if let Some(bar) = weak.upgrade() {
                        bar.hovered.set(hovered);
                        bar.invalidate_render();
                    }
                }),
            );
        }
        let weak = Rc::downgrade(self);
        self.register_routed_handler::<PointerEventArgs>(
            "on_pointer_pressed",
            Box::new(move |event, _| {
                if let Some(bar) = weak.upgrade()
                    && event.button == Some(MouseButton::Left)
                {
                    bar.pressed_at(event.position);
                }
            }),
        );
        let weak = Rc::downgrade(self);
        self.register_routed_handler::<PointerEventArgs>(
            "on_pointer_moved",
            Box::new(move |event, _| {
                if let Some(bar) = weak.upgrade() {
                    bar.dragged_to(event.position);
                }
            }),
        );
        for name in ["on_pointer_released", "on_pointer_canceled"] {
            let weak = Rc::downgrade(self);
            self.register_routed_handler::<PointerEventArgs>(
                name,
                Box::new(move |event, _| {
                    if name == "on_pointer_released" && event.button != Some(MouseButton::Left) {
                        return;
                    }
                    if let Some(bar) = weak.upgrade()
                        && bar.drag.take().is_some()
                    {
                        bar.invalidate_render();
                    }
                }),
            );
        }
    }

    /// Starts a thumb drag, or pages towards a press on the track.
    #[inherent]
    fn pressed_at(self: &Rc<Self>, position: Point) {
        let Some(list) = self.list.borrow().upgrade() else {
            return;
        };
        let track = self.arranged_height().unwrap_or(0.0);
        let Some((top, length)) = list.scroll_thumb(track) else {
            return;
        };
        let y = position.y - top_in_root(self.clone());
        if (top..top + length).contains(&y) {
            self.drag.set(Some(ThumbDrag {
                pointer: position.y,
                offset: list.scroll_offset(),
            }));
            self.invalidate_render();
        } else {
            // The release of the last thumb drag may never have come.
            self.drag.set(None);
            list.scroll_page(y > top);
        }
    }

    #[inherent]
    fn dragged_to(&self, position: Point) {
        let (Some(drag), Some(list)) = (self.drag.get(), self.list.borrow().upgrade()) else {
            return;
        };
        let track = self.arranged_height().unwrap_or(0.0);
        list.drag_thumb(track, drag.offset, position.y - drag.pointer);
    }
}

/// Top edge of `node` in the coordinates pointer events report. The list applies no transform of
/// its own, so arranged offsets are enough.
fn top_in_root(node: Rc<dyn UIElementExt>) -> f32 {
    let mut top = 0.0;
    let mut current = Some(node);
    while let Some(node) = current {
        top += node.arranged_offset().map_or(0.0, |offset| offset.y);
        current = node.visual_parent();
    }
    top
}
