//! Retained split-grid state and one-shot model persistence transactions.

use crate::core::layout::Orientation;
use crate::core::ui::{Grid, GridExt};
use crate::model::{DockLayoutModel, SplitAddress};
use std::rc::Rc;

pub(crate) struct SplitterSession {
    address: SplitAddress,
    boundary: usize,
    /// Arranged size of every pane when the drag began.
    pane_sizes: Vec<f32>,
}

impl SplitterSession {
    pub(crate) fn begin(
        address: SplitAddress,
        boundary: usize,
        grid: Rc<Grid>,
        orientation: Orientation,
    ) -> Option<Self> {
        let pane_sizes = match orientation {
            Orientation::Horizontal => grid.resolved_column_sizes(),
            Orientation::Vertical => grid.resolved_row_sizes(),
        };
        if pane_sizes.is_empty() {
            return None;
        }
        Some(Self {
            address,
            boundary,
            pane_sizes,
        })
    }

    pub(crate) fn address(&self) -> &SplitAddress {
        &self.address
    }

    pub(crate) fn boundary(&self) -> usize {
        self.boundary
    }

    /// `model` with the sizes the drag ended at.
    pub(crate) fn commit(
        mut self,
        model: &DockLayoutModel,
        cumulative_delta: f32,
    ) -> Option<DockLayoutModel> {
        if !cumulative_delta.is_finite() {
            return None;
        }
        *self.pane_sizes.get_mut(self.boundary)? += cumulative_delta;
        *self.pane_sizes.get_mut(self.boundary + 1)? -= cumulative_delta;
        model.with_split_sizes(&self.address, &self.pane_sizes)
    }
}
