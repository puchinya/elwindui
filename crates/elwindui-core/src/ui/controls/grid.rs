//! `elwindui::ui::Grid` — row/column layout, plus the attached-property read-back its cell placement uses.

use super::*;
use crate::layout::{
    GridTrackConstraint, grid_arrange_track_sizes, grid_arrange_track_sizes_from_measure,
    grid_cell_rects, grid_measure,
};

/// WPF/WinUI3-style row/column layout (`elwindui::ui::Grid`, docs/specs/dsl_spec.md §3). Each child's
/// cell placement comes from its own `UIElement::attached` bag (the `Grid::row`/`Grid::column`
/// attached properties it was constructed with, read back via `grid_cell_of` since only `Grid`
/// itself knows those two fields are `i32`), not a field on `Grid` itself — see `attached`'s
/// own doc comment. A child whose cell falls outside `row_definitions`/`column_definitions`'
/// bounds is clamped to the last row/column, mirroring `grid_arrange`'s own clamping. Row/column
/// spanning is out of scope for this pass (one child per cell) — a future `#[attached]
/// row_span`/`column_span` pair on `elwindui::ui::Grid` would extend this the same way `row`/`column`
/// were added, with no changes needed here beyond consulting the extra fields.
/// `rows`/`columns` (not `row_definitions`/`column_definitions`) to match `elwindui::ui::Grid`'s own
/// `#[param] rows`/`#[param] columns` names — `elwindui-codegen`'s setter-based construction calls
/// `.set_{param name}(..)` generically, so the Rust field/setter name must agree with the DSL's.
/// `Grid`'s own class trait (docs/design/runtime/ui_tree_design.md) — inherits `Layout` (like
/// `VerticalLayout`/`HorizontalLayout`), so `children` comes from that shared base rather than
/// being declared on `Grid` itself (`docs/specs/ui_spec.md#grid`).
/// Reads a child's `Grid::row`/`Grid::column` attached-property values back out of its
/// `UIElement::attached` bag — `Grid` is the only thing that knows those two fields are `i32`
/// and default to `0`, so it (not `UIElement`) owns this downcast, mirroring how
/// `elwindui-codegen`'s `emit_attached_setters` also resolves the field's declared type from the
/// owner (`Grid`) itself, never `UIElement`.
pub(crate) fn grid_cell_of(child: &Rc<dyn UIElementExt>) -> GridCell {
    GridCell {
        row: child.as_ui_element().get_attached("Grid", "row", 0i32),
        column: child.as_ui_element().get_attached("Grid", "column", 0i32),
    }
}

#[elwindui_macros::class(inherits = crate::ui::Layout)]
#[prop(rows: Vec<crate::layout::GridLength>)]
#[prop(columns: Vec<crate::layout::GridLength>)]
#[prop(row_spacing: Option<f32>)]
#[prop(column_spacing: Option<f32>)]
#[prop(row_constraints: Vec<crate::layout::GridTrackConstraint>)]
#[prop(column_constraints: Vec<crate::layout::GridTrackConstraint>)]
#[prop(attached, row: i32 = 0)]
#[prop(attached, column: i32 = 0)]
pub struct Grid {
    pub rows: RefCell<Vec<GridLength>>,
    pub columns: RefCell<Vec<GridLength>>,
    row_spacing: Cell<f32>,
    column_spacing: Cell<f32>,
    pub row_constraints: RefCell<Vec<GridTrackConstraint>>,
    pub column_constraints: RefCell<Vec<GridTrackConstraint>>,
    resolved_row_sizes: RefCell<Vec<f32>>,
    resolved_column_sizes: RefCell<Vec<f32>>,
    /// Each track's effective min size from the latest Measure (WinUI `CDefinitionBase`'s
    /// `EffectiveMinSize`), consumed by Arrange.
    measured_row_min_sizes: RefCell<Vec<f32>>,
    measured_column_min_sizes: RefCell<Vec<f32>>,
}

#[elwindui_macros::class]
impl Grid {
    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let children = self.children().to_vec();
        let cells: Vec<GridCell> = children.iter().map(grid_cell_of).collect();
        let rows = self.rows.borrow();
        let columns = self.columns.borrow();
        let row_constraints = self.row_constraints.borrow();
        let column_constraints = self.column_constraints.borrow();
        let row_spacing = self.row_spacing.get();
        let column_spacing = self.column_spacing.get();
        let track_available = grid_track_available(
            available,
            rows.len().max(1),
            columns.len().max(1),
            row_spacing,
            column_spacing,
        );

        // WinUI `CGrid::MeasureOverride`: every child is measured once, at the size its cell
        // group allows, except group-2 cells in the Auto-row × Star-column cyclic case. The
        // desired size is the sum of the tracks' effective min sizes, not the resolved Star
        // sizes, so a Star Grid reports its content size. See `crate::layout::grid_measure`.
        let result = grid_measure(
            &rows,
            &columns,
            &cells,
            track_available,
            &row_constraints,
            &column_constraints,
            &mut |index, cell_available| {
                let child = &children[index];
                child.measure(cell_available);
                child.measured_size().unwrap_or_default()
            },
        );

        let desired = Size {
            width: result.desired.width + grid_spacing_total(columns.len().max(1), column_spacing),
            height: result.desired.height + grid_spacing_total(rows.len().max(1), row_spacing),
        };
        *self.measured_row_min_sizes.borrow_mut() = result.row_min_sizes;
        *self.measured_column_min_sizes.borrow_mut() = result.column_min_sizes;
        desired
    }
    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        let children = self.children().to_vec();
        let cells: Vec<GridCell> = children.iter().map(grid_cell_of).collect();
        let rows = self.rows.borrow();
        let columns = self.columns.borrow();
        let row_constraints = self.row_constraints.borrow();
        let column_constraints = self.column_constraints.borrow();
        let row_spacing = self.row_spacing.get();
        let column_spacing = self.column_spacing.get();
        let track_area = grid_track_available(
            final_size,
            rows.len().max(1),
            columns.len().max(1),
            row_spacing,
            column_spacing,
        );
        // WinUI `CGrid::SetFinalSize` sizes the tracks from the effective min sizes its Measure
        // left on the definitions. Fall back to the children's DesiredSize only when this Grid
        // has no Measure result for the current definitions.
        let row_min_sizes = self.measured_row_min_sizes.borrow();
        let column_min_sizes = self.measured_column_min_sizes.borrow();
        let (row_sizes, col_sizes) = if row_min_sizes.len() == rows.len().max(1)
            && column_min_sizes.len() == columns.len().max(1)
        {
            grid_arrange_track_sizes_from_measure(
                track_area,
                &rows,
                &columns,
                &row_min_sizes,
                &column_min_sizes,
                &row_constraints,
                &column_constraints,
            )
        } else {
            let child_sizes: Vec<Size> = children
                .iter()
                .map(|c| c.measured_size().unwrap_or_default())
                .collect();
            grid_arrange_track_sizes(
                track_area,
                &rows,
                &columns,
                &cells,
                &child_sizes,
                &row_constraints,
                &column_constraints,
            )
        };
        drop((row_min_sizes, column_min_sizes));
        let child_rects = grid_cell_rects(&rows, &columns, &cells, &row_sizes, &col_sizes);
        let row_track_count = row_sizes.len();
        let column_track_count = col_sizes.len();
        *self.resolved_row_sizes.borrow_mut() = row_sizes;
        *self.resolved_column_sizes.borrow_mut() = col_sizes;
        for ((child, mut rect), cell) in children.iter().zip(child_rects).zip(&cells) {
            let row = (cell.row.max(0) as usize).min(row_track_count.saturating_sub(1));
            let column = (cell.column.max(0) as usize).min(column_track_count.saturating_sub(1));
            rect.x += column as f32 * column_spacing;
            rect.y += row as f32 * row_spacing;
            child.arrange(rect);
        }
        final_size
    }
    fn set_rows(&self, rows: Vec<GridLength>) {
        let changed = *self.rows.borrow() != rows;
        if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
            eprintln!(
                "[perf] grid_writer method=set_rows effective_changed={changed} actual_invalidate={}",
                changed
            );
        }
        if !changed {
            return;
        }
        *self.rows.borrow_mut() = rows;
        self.resolved_row_sizes.borrow_mut().clear();
        self.resolved_column_sizes.borrow_mut().clear();
        self.invalidate_measure();
    }
    fn set_columns(&self, columns: Vec<GridLength>) {
        let changed = *self.columns.borrow() != columns;
        if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
            eprintln!(
                "[perf] grid_writer method=set_columns effective_changed={changed} actual_invalidate={}",
                changed
            );
        }
        if !changed {
            return;
        }
        *self.columns.borrow_mut() = columns;
        self.resolved_column_sizes.borrow_mut().clear();
        self.resolved_row_sizes.borrow_mut().clear();
        self.invalidate_measure();
    }
    fn set_row_spacing(&self, spacing: f32) {
        let spacing = effective_grid_spacing(spacing);
        if self.row_spacing.get() == spacing {
            return;
        }
        self.row_spacing.set(spacing);
        self.resolved_row_sizes.borrow_mut().clear();
        self.resolved_column_sizes.borrow_mut().clear();
        self.invalidate_measure();
    }
    fn set_column_spacing(&self, spacing: f32) {
        let spacing = effective_grid_spacing(spacing);
        if self.column_spacing.get() == spacing {
            return;
        }
        self.column_spacing.set(spacing);
        self.resolved_row_sizes.borrow_mut().clear();
        self.resolved_column_sizes.borrow_mut().clear();
        self.invalidate_measure();
    }
    fn set_row_constraints(&self, constraints: Vec<GridTrackConstraint>) {
        if *self.row_constraints.borrow() == constraints {
            return;
        }
        *self.row_constraints.borrow_mut() = constraints;
        self.resolved_row_sizes.borrow_mut().clear();
        self.resolved_column_sizes.borrow_mut().clear();
        self.invalidate_measure();
    }
    fn set_column_constraints(&self, constraints: Vec<GridTrackConstraint>) {
        if *self.column_constraints.borrow() == constraints {
            return;
        }
        *self.column_constraints.borrow_mut() = constraints;
        self.resolved_column_sizes.borrow_mut().clear();
        self.resolved_row_sizes.borrow_mut().clear();
        self.invalidate_measure();
    }
    pub fn resolved_row_sizes(&self) -> Vec<f32> {
        self.resolved_row_sizes.borrow().clone()
    }
    pub fn resolved_column_sizes(&self) -> Vec<f32> {
        self.resolved_column_sizes.borrow().clone()
    }
    fn construct() -> Self {
        Self {
            base: Layout::construct(),
            rows: RefCell::new(Vec::new()),
            columns: RefCell::new(Vec::new()),
            row_spacing: Cell::new(0.0),
            column_spacing: Cell::new(0.0),
            row_constraints: RefCell::new(Vec::new()),
            column_constraints: RefCell::new(Vec::new()),
            resolved_row_sizes: RefCell::new(Vec::new()),
            resolved_column_sizes: RefCell::new(Vec::new()),
            measured_row_min_sizes: RefCell::new(Vec::new()),
            measured_column_min_sizes: RefCell::new(Vec::new()),
        }
    }
}

fn effective_grid_spacing(spacing: f32) -> f32 {
    if spacing.is_finite() && spacing > 0.0 {
        spacing
    } else {
        0.0
    }
}

fn grid_spacing_total(track_count: usize, spacing: f32) -> f32 {
    track_count.saturating_sub(1) as f32 * effective_grid_spacing(spacing)
}

fn grid_track_available(
    available: Size,
    row_count: usize,
    column_count: usize,
    row_spacing: f32,
    column_spacing: f32,
) -> Size {
    let subtract_spacing = |axis: f32, count: usize, spacing: f32| {
        if axis.is_finite() {
            (axis - grid_spacing_total(count, spacing)).max(0.0)
        } else {
            axis
        }
    };
    Size {
        width: subtract_spacing(available.width, column_count, column_spacing),
        height: subtract_spacing(available.height, row_count, row_spacing),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testsupport::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn star_column_content_beside_auto_columns_sizes_auto_rows_at_the_resolved_width() {
        // WinUI measures Star-column children again at the resolved Star width, so wrapped
        // content beside Auto columns contributes its wrapped height to an Auto row.
        let root = Grid::new();
        root.set_rows(vec![GridLength::Auto]);
        root.set_columns(vec![GridLength::Star(1.0), GridLength::Auto]);
        let text = WrapProbe::new(300.0, 20.0);
        text.set_attached("Grid", "column", 0i32);
        let action = MeasureProbe::new(size(24.0, 24.0));
        action.set_attached("Grid", "column", 1i32);
        root.children().add(text.clone());
        root.children().add(action.clone());
        let root_node: Rc<dyn UIElementExt> = root.clone();
        layout_root(&root_node, size(124.0, 400.0));
        // Star column = 124 - 24 = 100, so the 300-wide run wraps to three 20-pixel lines.
        assert_eq!(root.resolved_column_sizes(), vec![100.0, 24.0]);
        assert_eq!(root.resolved_row_sizes(), vec![60.0]);
        assert_eq!(text.arranged_height(), Some(60.0));
    }

    #[test]
    fn identical_track_definitions_do_not_invalidate_measure() {
        struct CountingHost {
            calls: RefCell<usize>,
        }

        impl RelayoutHost for CountingHost {
            fn request_relayout(&self, _dirty_group_id: u64, _kind: InvalidationKind) {
                *self.calls.borrow_mut() += 1;
            }
        }

        let root = Grid::new();
        let host = Rc::new(CountingHost {
            calls: RefCell::new(0),
        });
        root.set_invalidate_host(Some(host.clone()));
        let rows = vec![GridLength::Fixed(10.0)];
        let columns = vec![GridLength::Star(1.0)];

        root.set_rows(rows.clone());
        root.set_columns(columns.clone());
        assert_eq!(*host.calls.borrow(), 2);

        root.set_rows(rows);
        root.set_columns(columns);
        assert_eq!(*host.calls.borrow(), 2);

        root.set_row_spacing(8.0);
        root.set_column_spacing(12.0);
        assert_eq!(*host.calls.borrow(), 4);
        root.set_row_spacing(8.0);
        root.set_column_spacing(12.0);
        assert_eq!(*host.calls.borrow(), 4);
    }

    #[test]
    fn grid_measures_each_child_once_by_cell_group() {
        // WinUI `CGrid::MeasureOverride`. Single Auto row; Fixed(50)/Auto/Star(1.0) columns. The
        // Fixed and Auto cells are group 1 and the Star cell is group 3 (Auto row × Star column,
        // no group-2 cells): group 1 first, then the Star column is resolved, then group 3.
        let root = Grid::new();
        root.set_rows(vec![GridLength::Auto]);
        root.set_columns(vec![
            GridLength::Fixed(50.0),
            GridLength::Auto,
            GridLength::Star(1.0),
        ]);

        let fixed_child = MeasureProbe::new(size(10.0, 10.0));
        fixed_child.set_attached("Grid", "column", 0i32);
        let auto_child = MeasureProbe::new(size(30.0, 10.0));
        auto_child.set_attached("Grid", "column", 1i32);
        let star_child = MeasureProbe::new(size(20.0, 10.0));
        star_child.set_attached("Grid", "column", 2i32);

        root.children().add(fixed_child.clone());
        root.children().add(auto_child.clone());
        root.children().add(star_child.clone());

        root.measure(size(300.0, 100.0));

        // Every child is measured exactly once. An Auto track measures with infinity; the
        // Fixed column with its size; the Star column with what remains after 50 + 30.
        assert_eq!(
            fixed_child.calls.borrow().as_slice(),
            &[size(50.0, f32::INFINITY)]
        );
        assert_eq!(
            auto_child.calls.borrow().as_slice(),
            &[size(f32::INFINITY, f32::INFINITY)]
        );
        assert_eq!(
            star_child.calls.borrow().as_slice(),
            &[size(220.0, f32::INFINITY)]
        );
        // DesiredSize is the sum of the tracks' effective min sizes: 50 + 30 + 20 by 10.
        assert_eq!(root.measured_size(), Some(size(100.0, 10.0)));
    }

    #[test]
    fn cyclic_group_two_cells_are_measured_twice_and_others_once() {
        // Auto row × Star column (group 3) plus a Star row × Auto column cell (group 2): WinUI's
        // cyclic case measures group 2 with infinite height, resolves Star columns, measures
        // group 3, resolves Star rows, then measures group 2 again without its widths.
        let root = Grid::new();
        root.set_rows(vec![GridLength::Auto, GridLength::Star(1.0)]);
        root.set_columns(vec![GridLength::Auto, GridLength::Star(1.0)]);
        let group2 = MeasureProbe::new(size(40.0, 15.0));
        group2.set_attached("Grid", "row", 1i32);
        let group3 = MeasureProbe::new(size(20.0, 12.0));
        group3.set_attached("Grid", "column", 1i32);
        root.children().add(group2.clone());
        root.children().add(group3.clone());

        root.measure(size(200.0, 100.0));
        assert_eq!(
            group2.calls.borrow().as_slice(),
            &[
                size(f32::INFINITY, f32::INFINITY),
                size(f32::INFINITY, 88.0)
            ]
        );
        assert_eq!(
            group3.calls.borrow().as_slice(),
            &[size(160.0, f32::INFINITY)]
        );
        assert_eq!(root.measured_size(), Some(size(60.0, 27.0)));
    }

    #[test]
    fn nested_star_grids_measure_the_leaf_once_and_report_content_size() {
        let leaf = MeasureProbe::new(size(10.0, 10.0));
        let mut root: Rc<dyn UIElementExt> = leaf.clone();
        for _ in 0..12 {
            let grid = Grid::new();
            grid.set_rows(vec![GridLength::Fixed(80.0)]);
            grid.set_columns(vec![GridLength::Star(1.0)]);
            grid.children().add(root);
            root = grid;
        }

        root.measure(size(300.0, 80.0));
        assert_eq!(leaf.calls.borrow().as_slice(), &[size(300.0, 80.0)]);
        // A Star track's effective min is its content, so the Grid reports the leaf's width.
        assert_eq!(root.measured_size(), Some(size(10.0, 80.0)));
        root.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 80.0,
        });
        assert_eq!(leaf.arranged_width(), Some(300.0));
        assert_eq!(leaf.arranged_height(), Some(80.0));

        root.measure(size(320.0, 80.0));
        assert_eq!(leaf.calls.borrow().len(), 2);
        assert_eq!(leaf.last_available(), size(320.0, 80.0));
        assert_eq!(root.measured_size(), Some(size(10.0, 80.0)));
    }

    #[test]
    fn star_grid_keeps_spacing_and_track_constraints_in_one_measure() {
        let root = Grid::new();
        root.set_rows(vec![GridLength::Fixed(20.0)]);
        root.set_columns(vec![GridLength::Star(1.0), GridLength::Star(1.0)]);
        root.set_column_spacing(12.0);
        root.set_row_constraints(vec![GridTrackConstraint {
            min: Some(30.0),
            max: None,
        }]);
        root.set_column_constraints(vec![GridTrackConstraint {
            min: Some(200.0),
            max: None,
        }]);
        let left = MeasureProbe::new(size(10.0, 10.0));
        let right = MeasureProbe::new(size(10.0, 10.0));
        right.set_attached("Grid", "column", 1i32);
        root.children().add(left.clone());
        root.children().add(right.clone());

        root.measure(size(300.0, 80.0));
        assert_eq!(left.calls.borrow().as_slice(), &[size(200.0, 30.0)]);
        assert_eq!(right.calls.borrow().as_slice(), &[size(88.0, 30.0)]);
        // Effective mins: 200 (constraint) + 10 (content) + one 12 px gap; the Fixed row is
        // raised to its 30 px minimum.
        assert_eq!(root.measured_size(), Some(size(222.0, 30.0)));
        root.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 80.0,
        });
        assert_eq!(root.resolved_column_sizes(), vec![200.0, 88.0]);
        assert_eq!(right.arranged_offset(), Some(Point { x: 212.0, y: 0.0 }));
    }

    #[test]
    fn unconstrained_star_and_implicit_tracks_measure_once_with_infinity() {
        let root = Grid::new();
        root.set_rows(vec![GridLength::Fixed(30.0)]);
        root.set_columns(vec![GridLength::Star(1.0)]);
        let leaf = MeasureProbe::new(size(20.0, 10.0));
        root.children().add(leaf.clone());

        // An infinite axis treats Star as Auto (WinUI `treatStarAsAuto`).
        root.measure(size(f32::INFINITY, 80.0));
        assert_eq!(leaf.calls.borrow().as_slice(), &[size(f32::INFINITY, 30.0)]);
        assert_eq!(root.measured_size(), Some(size(20.0, 30.0)));

        // A missing column definition is an implicit Auto track: the leaf's constraint is
        // unchanged, so its measurement is reused.
        root.set_columns(Vec::new());
        root.measure(size(300.0, 80.0));
        assert_eq!(leaf.calls.borrow().len(), 1);
        assert_eq!(root.measured_size(), Some(size(20.0, 30.0)));
    }

    #[test]
    fn grid_resolved_track_sizes_are_empty_until_arrange_and_clear_on_definition_change() {
        let root = Grid::new();
        assert!(root.resolved_row_sizes().is_empty());
        assert!(root.resolved_column_sizes().is_empty());

        root.set_rows(vec![GridLength::Fixed(10.0)]);
        root.set_columns(vec![GridLength::Fixed(40.0), GridLength::Star(1.0)]);
        root.measure(Size {
            width: 200.0,
            height: 100.0,
        });
        root.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        });
        assert_eq!(root.resolved_row_sizes(), vec![10.0]);
        assert_eq!(root.resolved_column_sizes(), vec![40.0, 160.0]);

        root.set_columns(vec![GridLength::Fixed(80.0), GridLength::Star(1.0)]);
        assert!(root.resolved_row_sizes().is_empty());
        assert!(root.resolved_column_sizes().is_empty());
        root.measure(Size {
            width: 200.0,
            height: 100.0,
        });
        root.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        });
        assert_eq!(root.resolved_column_sizes(), vec![80.0, 120.0]);
    }

    #[test]
    fn grid_spacing_is_included_in_measure_and_arrange_but_not_track_sizes() {
        let root = Grid::new();
        root.set_rows(vec![GridLength::Star(1.0), GridLength::Star(1.0)]);
        root.set_columns(vec![GridLength::Star(1.0), GridLength::Star(1.0)]);
        root.set_row_spacing(12.0);
        root.set_column_spacing(12.0);

        let mut children = Vec::new();
        for row in 0..2 {
            for column in 0..2 {
                let child = MeasureProbe::new(size(10.0, 10.0));
                child.set_attached("Grid", "row", row);
                child.set_attached("Grid", "column", column);
                root.children().add(child.clone());
                children.push(child);
            }
        }

        root.measure(size(212.0, 112.0));
        assert_eq!(
            root.measured_size(),
            Some(size(32.0, 32.0)),
            "desired size is the content (two 10 px tracks) plus one row and column gap"
        );

        root.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 212.0,
            height: 112.0,
        });

        assert_eq!(root.resolved_column_sizes(), vec![100.0, 100.0]);
        assert_eq!(root.resolved_row_sizes(), vec![50.0, 50.0]);
        let lower_right = &children[3];
        assert_eq!(
            lower_right.arranged_offset(),
            Some(Point { x: 112.0, y: 62.0 })
        );
        assert_eq!(lower_right.arranged_width(), Some(100.0));
        assert_eq!(lower_right.arranged_height(), Some(50.0));

        root.set_column_spacing(f32::INFINITY);
        assert!(root.resolved_column_sizes().is_empty());
        assert!(root.resolved_row_sizes().is_empty());
        assert_eq!(root.column_spacing.get(), 0.0);
    }
}
