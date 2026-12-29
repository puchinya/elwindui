//! Row virtualization arithmetic (Issue #416): which rows a scrolled viewport shows, using
//! measured heights where they are known and an estimate where they are not. It holds no element
//! and builds none, so any vertically virtualized control can use it.

/// Rows kept realized on each side of the visible ones.
pub(crate) const OVERSCAN_ROWS: usize = 4;
/// Estimated height before any row has been measured.
const DEFAULT_ROW_HEIGHT: f32 = 36.0;
/// A row never counts as less than this, so a viewport always holds a bounded number of rows.
const MIN_ROW_HEIGHT: f32 = 1.0;

/// Known and estimated row heights.
#[derive(Debug, Default, Clone)]
pub(crate) struct RowHeights {
    fixed: Option<f32>,
    measured: Vec<Option<f32>>,
    measured_sum: f32,
    measured_count: usize,
    last_average: Option<f32>,
}

impl RowHeights {
    /// Forgets the measured heights (their average stays the estimate) for `count` rows.
    pub(crate) fn reset(&mut self, count: usize) {
        self.last_average = Some(self.estimate());
        self.measured.clear();
        self.measured.resize(count, None);
        self.measured_sum = 0.0;
        self.measured_count = 0;
    }

    /// Gives every row `height`, or with `None` lets each row measure itself.
    pub(crate) fn set_fixed(&mut self, height: Option<f32>) {
        let height = height
            .filter(|height| height.is_finite())
            .map(|height| height.max(MIN_ROW_HEIGHT));
        if self.fixed != height {
            self.fixed = height;
            self.last_average = None;
            self.measured.fill(None);
            self.measured_sum = 0.0;
            self.measured_count = 0;
        }
    }

    pub(crate) fn fixed(&self) -> Option<f32> {
        self.fixed
    }

    /// Records the measured height of row `index` and returns the height it counts as.
    pub(crate) fn record(&mut self, index: usize, height: f32) -> f32 {
        if let Some(fixed) = self.fixed {
            return fixed;
        }
        let height = if height.is_finite() {
            height.max(MIN_ROW_HEIGHT)
        } else {
            DEFAULT_ROW_HEIGHT
        };
        if let Some(slot) = self.measured.get_mut(index) {
            match slot.replace(height) {
                Some(previous) => self.measured_sum += height - previous,
                None => {
                    self.measured_sum += height;
                    self.measured_count += 1;
                }
            }
        }
        height
    }

    fn estimate(&self) -> f32 {
        if let Some(fixed) = self.fixed {
            fixed
        } else if self.measured_count > 0 {
            (self.measured_sum / self.measured_count as f32).max(MIN_ROW_HEIGHT)
        } else {
            self.last_average.unwrap_or(DEFAULT_ROW_HEIGHT)
        }
    }

    pub(crate) fn height(&self, index: usize) -> f32 {
        if let Some(fixed) = self.fixed {
            return fixed;
        }
        self.measured
            .get(index)
            .copied()
            .flatten()
            .unwrap_or_else(|| self.estimate())
    }

    /// The height of row `index` when it is fixed or has been measured.
    pub(crate) fn known(&self, index: usize) -> Option<f32> {
        self.fixed
            .or_else(|| self.measured.get(index).copied().flatten())
    }

    pub(crate) fn total(&self) -> f32 {
        self.offset_of(self.measured.len())
    }

    /// Distance from the top of the content to the top of row `index`.
    pub(crate) fn offset_of(&self, index: usize) -> f32 {
        let index = index.min(self.measured.len());
        if let Some(fixed) = self.fixed {
            return fixed * index as f32;
        }
        let estimate = self.estimate();
        self.measured[..index]
            .iter()
            .map(|height| height.unwrap_or(estimate))
            .sum()
    }

    /// The scroll position `offset` below the top of the content.
    pub(crate) fn position_at(&self, offset: f32) -> ScrollPosition {
        let mut remaining = offset.max(0.0);
        let count = self.measured.len();
        if let Some(fixed) = self.fixed {
            let index = ((remaining / fixed) as usize).min(count.saturating_sub(1));
            return ScrollPosition {
                index,
                into_row: remaining - fixed * index as f32,
            };
        }
        let estimate = self.estimate();
        for (index, height) in self.measured.iter().enumerate() {
            let height = height.unwrap_or(estimate);
            if remaining < height || index + 1 == count {
                return ScrollPosition {
                    index,
                    into_row: remaining,
                };
            }
            remaining -= height;
        }
        ScrollPosition::default()
    }
}

/// The top edge of the viewport: `into_row` below the top of row `index`. Anchoring to a row
/// keeps the visible rows in place while estimated heights above them are replaced by measured
/// ones.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct ScrollPosition {
    pub(crate) index: usize,
    pub(crate) into_row: f32,
}

/// The rows a viewport shows.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct RowWindow {
    pub(crate) position: ScrollPosition,
    /// First visible row and the one after the last.
    pub(crate) first: usize,
    pub(crate) end: usize,
    /// Whether the last row's bottom edge is visible.
    pub(crate) at_end: bool,
}

impl RowWindow {
    /// The rows to keep realized: the visible ones and [`OVERSCAN_ROWS`] on each side.
    pub(crate) fn realized(&self, count: usize) -> std::ops::Range<usize> {
        self.first.saturating_sub(OVERSCAN_ROWS)..(self.end + OVERSCAN_ROWS).min(count)
    }

    pub(crate) fn can_scroll(&self, delta: f32) -> bool {
        if delta < 0.0 {
            self.position.index > 0 || self.position.into_row > 0.0
        } else {
            delta > 0.0 && !self.at_end
        }
    }
}

const EDGE_TOLERANCE: f32 = 0.5;

/// Finds the visible rows for a viewport `viewport` tall whose top is `position`, pulling the
/// position back inside the content. `reveal` first scrolls as little as possible to show that
/// row. `height` measures a row (building it when needed) and is only asked about rows at the
/// edges of the resulting window; `is_built` tells whether a row is already built.
pub(crate) fn row_window(
    count: usize,
    viewport: f32,
    position: ScrollPosition,
    reveal: Option<usize>,
    is_built: &dyn Fn(usize) -> bool,
    height: &mut dyn FnMut(usize) -> f32,
) -> RowWindow {
    if count == 0 || viewport <= 0.0 {
        return RowWindow {
            at_end: count == 0,
            ..RowWindow::default()
        };
    }
    let mut position = position;
    if position.index >= count {
        position = bottom_aligned(count - 1, viewport, height);
    }
    if let Some(row) = reveal.map(|row| row.min(count - 1)) {
        position = reveal_row(row, viewport, position, is_built, height);
    }
    while position.into_row < 0.0 && position.index > 0 {
        position.index -= 1;
        position.into_row += height(position.index);
    }
    position.into_row = position.into_row.max(0.0);
    while position.index + 1 < count {
        let row = height(position.index);
        if position.into_row < row {
            break;
        }
        position.into_row -= row;
        position.index += 1;
    }
    let (end, bottom) = fill(count, viewport, position, height);
    if end == count && bottom < viewport {
        // The content ends above the bottom edge: align the last row with it, or show
        // everything from the top when it all fits.
        let position = bottom_aligned(count - 1, viewport, height);
        let (end, bottom) = fill(count, viewport, position, height);
        return RowWindow {
            position,
            first: position.index,
            end,
            at_end: end == count && bottom <= viewport + EDGE_TOLERANCE,
        };
    }
    RowWindow {
        position,
        first: position.index,
        end,
        at_end: end == count && bottom <= viewport + EDGE_TOLERANCE,
    }
}

/// Walks down from `position` until the viewport is covered. Returns the row after the last
/// visible one and the bottom edge reached, relative to the viewport.
fn fill(
    count: usize,
    viewport: f32,
    position: ScrollPosition,
    height: &mut dyn FnMut(usize) -> f32,
) -> (usize, f32) {
    let mut bottom = -position.into_row;
    let mut end = position.index;
    while end < count && bottom < viewport {
        bottom += height(end);
        end += 1;
    }
    (end, bottom)
}

/// The position whose viewport ends at the bottom of `row`, or the top of the content when the
/// rows up to `row` are shorter than the viewport.
fn bottom_aligned(
    row: usize,
    viewport: f32,
    height: &mut dyn FnMut(usize) -> f32,
) -> ScrollPosition {
    let mut index = row;
    let mut covered = height(row);
    while covered < viewport && index > 0 {
        index -= 1;
        covered += height(index);
    }
    ScrollPosition {
        index,
        into_row: (covered - viewport).max(0.0),
    }
}

fn reveal_row(
    row: usize,
    viewport: f32,
    position: ScrollPosition,
    is_built: &dyn Fn(usize) -> bool,
    height: &mut dyn FnMut(usize) -> f32,
) -> ScrollPosition {
    let top_aligned = ScrollPosition {
        index: row,
        into_row: 0.0,
    };
    if row <= position.index {
        return if row < position.index || position.into_row > 0.0 {
            top_aligned
        } else {
            position
        };
    }
    // Rows between the top and `row` that are not built yet cannot be showing.
    let mut top = -position.into_row;
    let mut below = false;
    for index in position.index..row {
        if top >= viewport || !is_built(index) {
            below = true;
            break;
        }
        top += height(index);
    }
    let row_height = height(row);
    if !below && top + row_height <= viewport + EDGE_TOLERANCE {
        return position;
    }
    if row_height >= viewport {
        return top_aligned;
    }
    bottom_aligned(row, viewport, height)
}

/// The scrollbar thumb of a track `track` long: its offset and length.
pub(crate) fn thumb(track: f32, viewport: f32, total: f32, offset: f32) -> Option<(f32, f32)> {
    const MIN_THUMB: f32 = 24.0;
    if !(total > viewport + EDGE_TOLERANCE && viewport > 0.0 && track > 0.0) {
        return None;
    }
    let length = (track * viewport / total).max(MIN_THUMB).min(track);
    let travel = track - length;
    let progress = (offset / (total - viewport)).clamp(0.0, 1.0);
    Some((travel * progress, length))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    fn window(
        heights: &[f32],
        viewport: f32,
        position: ScrollPosition,
        reveal: Option<usize>,
    ) -> (RowWindow, usize) {
        let asked = RefCell::new(BTreeSet::new());
        let window = row_window(
            heights.len(),
            viewport,
            position,
            reveal,
            &|index| asked.borrow().contains(&index),
            &mut |index| {
                asked.borrow_mut().insert(index);
                heights[index]
            },
        );
        let asked = asked.borrow().len();
        (window, asked)
    }

    fn at(index: usize, into_row: f32) -> ScrollPosition {
        ScrollPosition { index, into_row }
    }

    #[test]
    fn empty_short_and_exact_content_start_at_the_top() {
        assert_eq!(window(&[], 100.0, at(5, 3.0), None).0.end, 0);
        assert!(window(&[], 100.0, at(5, 3.0), None).0.at_end);
        for heights in [vec![20.0], vec![20.0, 30.0], vec![50.0, 50.0]] {
            let (window, _) = window(&heights, 100.0, at(heights.len() - 1, 10.0), None);
            assert_eq!(window.position, at(0, 0.0), "{heights:?}");
            assert_eq!(window.end, heights.len());
            assert!(window.at_end);
        }
    }

    #[test]
    fn scrolling_normalizes_across_rows_of_uneven_height() {
        let heights = [10.0, 40.0, 20.0, 60.0, 30.0, 200.0, 10.0];
        assert_eq!(
            window(&heights, 50.0, at(0, 55.0), None).0.position,
            at(2, 5.0)
        );
        assert_eq!(
            window(&heights, 50.0, at(3, -25.0), None).0.position,
            at(1, 35.0)
        );
        assert_eq!(
            window(&heights, 50.0, at(0, -25.0), None).0.position,
            at(0, 0.0)
        );
        let (end, _) = window(&heights, 50.0, at(6, 5.0), None);
        assert_eq!(end.position, at(5, 160.0));
        assert!(end.at_end && !end.can_scroll(1.0) && end.can_scroll(-1.0));
    }

    #[test]
    fn a_shrunk_list_keeps_a_position_inside_the_content() {
        let (window, asked) = window(&[10.0; 20], 50.0, at(900, 0.0), None);
        assert_eq!(window.position, at(15, 0.0));
        assert!(asked <= 6);
    }

    #[test]
    fn reveal_moves_as_little_as_possible() {
        let heights = [10.0; 100];
        // Already visible, above, partly above, and below.
        assert_eq!(
            window(&heights, 50.0, at(10, 0.0), Some(14)).0.position,
            at(10, 0.0)
        );
        assert_eq!(
            window(&heights, 50.0, at(10, 0.0), Some(4)).0.position,
            at(4, 0.0)
        );
        assert_eq!(
            window(&heights, 50.0, at(10, 5.0), Some(10)).0.position,
            at(10, 0.0)
        );
        assert_eq!(
            window(&heights, 50.0, at(10, 5.0), Some(15)).0.position,
            at(11, 0.0)
        );
        assert_eq!(
            window(&[60.0; 9], 50.0, at(0, 0.0), Some(3)).0.position,
            at(3, 0.0)
        );
    }

    #[test]
    fn a_far_jump_asks_only_about_the_rows_it_shows() {
        let (window, asked) = window(&vec![10.0; 10_000], 50.0, at(0, 0.0), Some(9_000));
        assert_eq!(window.position, at(8_996, 0.0));
        assert!(asked <= 7, "asked about {asked} rows");
    }

    #[test]
    fn heights_mix_measured_rows_with_an_estimate() {
        let mut heights = RowHeights::default();
        heights.reset(100);
        heights.record(0, 10.0);
        heights.record(1, 30.0);
        heights.record(1, 50.0);
        assert_eq!(heights.offset_of(2), 60.0);
        assert_eq!(heights.total(), 60.0 + 98.0 * 30.0);
        assert_eq!(heights.position_at(65.0), at(2, 5.0));
        heights.reset(2);
        assert_eq!(
            heights.total(),
            60.0,
            "the average survives as the estimate"
        );
        heights.set_fixed(Some(8.0));
        assert_eq!((heights.total(), heights.record(0, 99.0)), (16.0, 8.0));
        assert_eq!(heights.position_at(9.0), at(1, 1.0));
        heights.set_fixed(Some(f32::NAN));
        assert_eq!(heights.fixed(), None);
        heights.reset(1);
        assert_eq!(heights.record(0, 0.0), MIN_ROW_HEIGHT);
    }

    #[test]
    fn the_thumb_covers_the_track_and_hides_when_everything_fits() {
        assert_eq!(thumb(100.0, 100.0, 100.0, 0.0), None);
        assert_eq!(thumb(100.0, 100.0, 200.0, 0.0), Some((0.0, 50.0)));
        assert_eq!(thumb(100.0, 100.0, 200.0, 100.0), Some((50.0, 50.0)));
        assert_eq!(thumb(100.0, 100.0, 100_000.0, 1e9), Some((76.0, 24.0)));
    }
}
