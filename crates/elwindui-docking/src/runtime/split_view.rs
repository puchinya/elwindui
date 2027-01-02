//! Retained split-grid state and one-shot model persistence transactions.

use crate::core::layout::{GridLength, Orientation};
use crate::core::ui::{Grid, GridExt};
use crate::model::{DockLayoutModel, SplitAddress};
use elwindui_custom_controls::MIN_STAR_WEIGHT;
use std::rc::Rc;

pub(crate) struct SplitterSession {
    address: SplitAddress,
    boundary: usize,
    /// Arranged size of every pane when the drag began.
    pane_sizes: Vec<f32>,
    /// Which panes had star tracks then.
    stars: Vec<bool>,
}

impl SplitterSession {
    pub(crate) fn begin(
        address: SplitAddress,
        boundary: usize,
        grid: Rc<Grid>,
        orientation: Orientation,
    ) -> Option<Self> {
        let (pane_sizes, tracks) = match orientation {
            Orientation::Horizontal => (grid.resolved_column_sizes(), grid.columns.borrow()),
            Orientation::Vertical => (grid.resolved_row_sizes(), grid.rows.borrow()),
        };
        let stars: Vec<_> = tracks
            .iter()
            .map(|track| matches!(track, GridLength::Star(_)))
            .collect();
        if stars.len() != pane_sizes.len() || boundary + 1 >= stars.len() {
            return None;
        }
        Some(Self {
            address,
            boundary,
            pane_sizes,
            stars,
        })
    }

    pub(crate) fn address(&self) -> &SplitAddress {
        &self.address
    }

    pub(crate) fn boundary(&self) -> usize {
        self.boundary
    }

    /// `model` with the weights that rebuild the split as the splitter left its Grid: two star
    /// panes weight every pane by its size, keeping the total. Otherwise the star panes still share
    /// the rest by their own weights, and only the fixed panes of the pair changed.
    pub(crate) fn commit(
        self,
        model: &DockLayoutModel,
        cumulative_delta: f32,
    ) -> Option<DockLayoutModel> {
        if !cumulative_delta.is_finite() {
            return None;
        }
        let pair = [self.boundary, self.boundary + 1];
        let mut sizes = self.pane_sizes.clone();
        sizes[pair[0]] += cumulative_delta;
        sizes[pair[1]] -= cumulative_delta;
        let sizes: Vec<_> = sizes
            .into_iter()
            .map(|size| size.max(MIN_STAR_WEIGHT))
            .collect();
        model.with_split_weights(&self.address, |weights| {
            if weights.len() != sizes.len() {
                return None;
            }
            if pair.iter().all(|pane| self.stars[*pane]) {
                let scale = weights.iter().sum::<f32>() / sizes.iter().sum::<f32>();
                for (weight, size) in weights.iter_mut().zip(&sizes) {
                    *weight = size * scale;
                }
            } else {
                for pane in pair.into_iter().filter(|pane| !self.stars[*pane]) {
                    weights[pane] *= sizes[pane] / self.pane_sizes[pane].max(MIN_STAR_WEIGHT);
                }
            }
            Some(())
        })
    }
}
