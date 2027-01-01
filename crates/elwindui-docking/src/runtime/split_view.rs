//! Retained split-grid state and one-shot model persistence transactions.

use crate::core::layout::Orientation;
use crate::core::ui::{Grid, GridExt};
use crate::model::{DockLayoutModel, SplitAddress};
use std::rc::Rc;

pub(crate) struct SplitterSession {
    original: DockLayoutModel,
    address: SplitAddress,
    boundary: usize,
    /// Arranged size of every pane when the drag began.
    pane_sizes: Vec<f32>,
    captured: bool,
}

impl SplitterSession {
    pub(crate) fn begin(
        model: &DockLayoutModel,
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
            original: model.clone(),
            address,
            boundary,
            pane_sizes,
            captured: true,
        })
    }

    pub(crate) fn address(&self) -> &SplitAddress {
        &self.address
    }

    pub(crate) fn cancel(&mut self) {
        self.captured = false;
    }

    pub(crate) fn commit(&mut self, cumulative_delta: f32) -> Option<DockLayoutModel> {
        if !self.captured || !cumulative_delta.is_finite() {
            return None;
        }
        self.captured = false;
        // A click chooses no size, and the arranged sizes may be limited ones. The splitter's own
        // limiting leaves a rounding remainder at the end of the range.
        if cumulative_delta.abs() < 0.01 {
            return None;
        }
        let mut sizes = self.pane_sizes.clone();
        *sizes.get_mut(self.boundary)? += cumulative_delta;
        *sizes.get_mut(self.boundary + 1)? -= cumulative_delta;
        self.original.with_split_sizes(&self.address, &sizes)
    }
}
