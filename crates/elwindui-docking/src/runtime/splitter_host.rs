//! Pane Grid cell that keeps a splitter's hit target at its full extent.

use crate::core::base::{Rect, Size, Vector};
use crate::core::ui::{ControlExt, UIElementExt, VisualTransform};
use crate::runtime::metrics::SPLITTER_HIT_SIZE;
use crate::snapshot::SnapshotOrientation;
use elwindui_custom_controls::{
    CustomGridSplitter, CustomGridSplitterExt, GridResizeBehavior, GridResizeDirection,
};
use std::rc::Rc;

/// Occupies the cell of the pane that follows one splitter and arranges the splitter there.
///
/// A Grid cell limits its child to the track's size, so a splitter placed in the cell directly
/// would shrink with the pane and disappear once the pane is closed. This host takes the cell's
/// size instead and always gives the splitter `SPLITTER_HIT_SIZE` on the split axis. It asks for
/// nothing on that axis, so the splitter never contributes to a pane track.
#[elwindui::component(inherits Control)]
pub(crate) struct SplitterHost {
    #[state(default = true)]
    horizontal: bool,
    template: template_view!(|_this: Self| {
        elwindui_custom_controls::CustomGridSplitter {
            parent_level: 1
            resize_behavior: GridResizeBehavior::PreviousAndCurrent
        }
    }),
}

#[elwindui::component]
impl SplitterHost {
    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let Some(root) = self.__template_root() else {
            return Size::default();
        };
        if self.horizontal() {
            root.measure(Size {
                width: SPLITTER_HIT_SIZE,
                height: available.height,
            });
            Size {
                width: 0.0,
                height: root.measured_size().unwrap_or_default().height,
            }
        } else {
            root.measure(Size {
                width: available.width,
                height: SPLITTER_HIT_SIZE,
            });
            Size {
                width: root.measured_size().unwrap_or_default().width,
                height: 0.0,
            }
        }
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        if let Some(root) = self.__template_root() {
            let (width, height) = if self.horizontal() {
                (SPLITTER_HIT_SIZE, final_size.height)
            } else {
                (final_size.width, SPLITTER_HIT_SIZE)
            };
            root.arrange(Rect {
                x: 0.0,
                y: 0.0,
                width,
                height,
            });
        }
        final_size
    }
}

impl SplitterHost {
    pub(crate) fn new_host() -> Rc<Self> {
        let host = Self::new();
        // The splitter is drawn and hit in the gap, outside this cell. An inherited clip would hide
        // it there, so only this host opts out; a clipping ancestor still applies its own clip.
        host.set_clip_to_bounds(Some(false));
        // Reconciliation wires the splitter before the first layout pass.
        host.apply_template();
        host
    }

    /// Calls `action` with the hosted splitter.
    pub(crate) fn with_splitter(&self, action: impl FnOnce(&CustomGridSplitter)) {
        let root = self
            .__template_root()
            .expect("SplitterHost applies its template when created");
        action(
            root.as_any()
                .downcast_ref::<CustomGridSplitter>()
                .expect("SplitterHost template root is a CustomGridSplitter"),
        );
    }

    /// Places the host in the pane track after boundary `index` and shifts the splitter back into
    /// the spacing gap. Only changed values are written, so an unchanged splitter keeps its layout.
    pub(crate) fn configure(&self, orientation: SnapshotOrientation, index: usize) {
        let following = (index + 1) as i32;
        let horizontal = orientation == SnapshotOrientation::Horizontal;
        let (direction, row, column, translation) = if horizontal {
            (
                GridResizeDirection::Columns,
                0,
                following,
                Vector {
                    x: -SPLITTER_HIT_SIZE,
                    y: 0.0,
                },
            )
        } else {
            (
                GridResizeDirection::Rows,
                following,
                0,
                Vector {
                    x: 0.0,
                    y: -SPLITTER_HIT_SIZE,
                },
            )
        };
        self.set_attached_if_changed("Grid", "row", row);
        self.set_attached_if_changed("Grid", "column", column);
        if self.horizontal() != horizontal {
            self.set_horizontal(horizontal);
            self.invalidate_measure();
        }
        self.with_splitter(|splitter| {
            if splitter.resize_direction() != direction {
                splitter.set_resize_direction(direction);
            }
            let transform = VisualTransform::new(translation, 1.0, 0.0);
            if splitter.visual_transform() != transform {
                splitter.set_visual_transform(transform);
            }
        });
    }
}
