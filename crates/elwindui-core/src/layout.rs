use crate::base::{Rect, Size};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

/// WinUI3's `HorizontalAlignment` — a property of the *element itself* (via `UIElementBase`), not
/// of whatever container it happens to sit in (see `elwindui_core::ui`'s `UIElement` trait).
/// `Stretch` is every element's default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HorizontalAlignment {
    Left,
    Center,
    Right,
    Stretch,
}

/// WinUI3's `VerticalAlignment` — see `HorizontalAlignment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlignment {
    Top,
    Center,
    Bottom,
    Stretch,
}

/// WinUI3's `Visibility` — only `Visible` (the default) and `Collapsed` exist (unlike WPF, which
/// also has a `Hidden` value). `Collapsed` is handled by `elwindui_core::ui`'s `measure`/
/// `measure_and_align`/`arrange`/`hit_test_at`: a `Collapsed` element takes no space in its
/// parent's layout and is skipped entirely during rendering and hit-testing, along with its whole
/// subtree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Visible,
    Collapsed,
}

/// WinUI3's `FrameworkElement.MeasureCore`-style constraint application: clamps `size` to
/// `min`/`max` on each axis independently (an unset bound imposes no clamp on that side —
/// `elwindui_core::ui::UIElement`'s `min_width`/`max_width`/etc. are `Option<f32>`, WinUI3's
/// own `NaN`-sentinel equivalent). Used twice per `measure` call (`elwindui_core::ui`'s `measure`/
/// `measure_and_align`): once on the space handed down to `measure_override`, once on its
/// returned desired size.
pub fn apply_size_constraints(
    size: Size,
    min_width: Option<f32>,
    max_width: Option<f32>,
    min_height: Option<f32>,
    max_height: Option<f32>,
) -> Size {
    let clamp = |value: f32, min: Option<f32>, max: Option<f32>| -> f32 {
        let value = min.map_or(value, |min| value.max(min));
        max.map_or(value, |max| value.min(max))
    };
    Size {
        width: clamp(size.width, min_width, max_width),
        height: clamp(size.height, min_height, max_height),
    }
}

/// Shrinks `size` by a uniform `margin` on every side (never below zero) — the "how much room is
/// actually left for me to measure into" half of `UIElement`'s generic Margin handling.
pub fn shrink_by_margin(size: Size, margin: f32) -> Size {
    Size {
        width: (size.width - 2.0 * margin).max(0.0),
        height: (size.height - 2.0 * margin).max(0.0),
    }
}

/// The inverse of `shrink_by_margin` — what an element's *own* desired size (margin excluded)
/// grows back into once its margin is added back, for reporting to whatever measured it.
pub fn grow_by_margin(size: Size, margin: f32) -> Size {
    Size {
        width: size.width + 2.0 * margin,
        height: size.height + 2.0 * margin,
    }
}

/// Shrinks `rect` by a uniform `margin` on every side (never below zero), keeping it centered
/// within the original bounds — the "arrange" half of `UIElement`'s generic Margin handling.
pub fn shrink_rect_by_margin(rect: Rect, margin: f32) -> Rect {
    Rect {
        x: rect.x + margin,
        y: rect.y + margin,
        width: (rect.width - 2.0 * margin).max(0.0),
        height: (rect.height - 2.0 * margin).max(0.0),
    }
}

/// Applies `h_align`/`v_align` to an element whose own desired size is `desired`, within `slot`
/// (the space its parent granted it, margin already excluded) — `Stretch` on an axis uses `slot`'s
/// full extent on that axis; any other value keeps `desired`'s size on that axis, positioned at
/// the corresponding edge/center of `slot`. This is `UIElement`'s generic per-element Arrange
/// step (see `elwindui_core::ui`), applied uniformly regardless of element kind — not specific
/// to `Stack` children the way the old `cross_align`-on-the-container design was.
pub fn align_within(
    slot: Rect,
    desired: Size,
    h_align: HorizontalAlignment,
    v_align: VerticalAlignment,
) -> Rect {
    let width = match h_align {
        HorizontalAlignment::Stretch => slot.width,
        _ => desired.width.min(slot.width),
    };
    let height = match v_align {
        VerticalAlignment::Stretch => slot.height,
        _ => desired.height.min(slot.height),
    };
    let x = match h_align {
        HorizontalAlignment::Left | HorizontalAlignment::Stretch => slot.x,
        HorizontalAlignment::Center => slot.x + (slot.width - width) / 2.0,
        HorizontalAlignment::Right => slot.x + (slot.width - width),
    };
    let y = match v_align {
        VerticalAlignment::Top | VerticalAlignment::Stretch => slot.y,
        VerticalAlignment::Center => slot.y + (slot.height - height) / 2.0,
        VerticalAlignment::Bottom => slot.y + (slot.height - height),
    };
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// Pure `VerticalLayout`/`HorizontalLayout` arrangement math — no widgets, no `Rc`/`RefCell`, just
/// sizes in and rects out, so it's trivially unit-testable (see tests below) independent of any
/// backend.
///
/// Main-axis size is always each child's own measured ("Auto") size — there is no WinUI3
/// `Grid`-style per-child fixed/`*`-proportional sizing yet (planned as a future `Grid` element).
/// Cross-axis: unlike the old container-level `cross_align`, this returns each child's "slot"
/// spanning the *entire* cross-axis extent of `available` — actually aligning/sizing a child
/// within its slot (`Stretch` vs `Start`/`Center`/`End`) is `elwindui_core::ui`'s generic
/// per-element `arrange` wrapper's job now, driven by that *child's own*
/// `HorizontalAlignment`/`VerticalAlignment`, not a single setting the container applies to every
/// child uniformly.
pub fn stack_arrange(
    available: Size,
    orientation: Orientation,
    spacing: f32,
    child_sizes: &[Size],
) -> Vec<Rect> {
    let main_of = |s: Size| match orientation {
        Orientation::Horizontal => s.width,
        Orientation::Vertical => s.height,
    };
    let available_cross = match orientation {
        Orientation::Horizontal => available.height,
        Orientation::Vertical => available.width,
    };

    let mut rects = Vec::with_capacity(child_sizes.len());
    let mut cursor = 0.0_f32;
    for &size in child_sizes {
        let child_main = main_of(size);
        rects.push(match orientation {
            Orientation::Horizontal => Rect {
                x: cursor,
                y: 0.0,
                width: child_main,
                height: available_cross,
            },
            Orientation::Vertical => Rect {
                x: 0.0,
                y: cursor,
                width: available_cross,
                height: child_main,
            },
        });
        cursor += child_main + spacing;
    }

    rects
}

/// The "natural" size a stack of `child_sizes` wants, independent of any `available` space: sum
/// along the main axis (plus inter-child `spacing`), max along the cross axis. Shared by a
/// container's own `measure_override`/`intrinsicContentSize` (nesting one layout inside another
/// needs the outer one to know the inner one's natural size).
pub fn stack_natural_size(orientation: Orientation, spacing: f32, child_sizes: &[Size]) -> Size {
    let main_of = |s: Size| match orientation {
        Orientation::Horizontal => s.width,
        Orientation::Vertical => s.height,
    };
    let cross_of = |s: Size| match orientation {
        Orientation::Horizontal => s.height,
        Orientation::Vertical => s.width,
    };

    let natural_cross = child_sizes
        .iter()
        .copied()
        .map(cross_of)
        .fold(0.0_f32, f32::max);
    let total_main: f32 = child_sizes.iter().copied().map(main_of).sum::<f32>()
        + if child_sizes.is_empty() {
            0.0
        } else {
            spacing * (child_sizes.len() - 1) as f32
        };

    match orientation {
        Orientation::Horizontal => Size {
            width: total_main,
            height: natural_cross,
        },
        Orientation::Vertical => Size {
            width: natural_cross,
            height: total_main,
        },
    }
}

/// WPF/WinUI3-style `Grid` sizing unit — `Auto` (a track's size follows its content's natural
/// size), `Fixed(px)` (a literal size), or `Star(weight)` (a share of whatever space is left after
/// every `Fixed`/`Auto` track has taken its own size, proportional to `weight` among all `Star`
/// tracks — WPF's `*`/`2*` etc.). See `elwindui::ui::Grid`, docs/specs/dsl_spec.md.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridLength {
    Auto,
    Fixed(f32),
    Star(f32),
}

/// Per-track size limits owned by a Grid. Missing values are normalized to an
/// unconstrained lower/upper bound when track resolution runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GridTrackConstraint {
    pub min: Option<f32>,
    pub max: Option<f32>,
}

impl GridTrackConstraint {
    /// Returns the finite, ordered bounds used by Grid layout math.
    pub fn effective(self) -> (f32, f32) {
        let min = self
            .min
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
            .max(0.0);
        let max = self
            .max
            .filter(|value| value.is_finite())
            .unwrap_or(f32::INFINITY)
            .max(min);
        (min, max)
    }
}

/// A `Grid`-child's attached `Grid::row`/`Grid::column` position (docs/specs/dsl_spec.md §3) —
/// 0-indexed, defaulting to the top-left cell (`0, 0`) like WPF's own `Grid.Row`/`Grid.Column`
/// defaults. Row/column spanning isn't implemented yet (each cell holds exactly one child).
/// Not stored as this shape anywhere — `elwindui_core::ui::UIElement::attached` holds `row`/
/// `column` independently in its generic type-erased bag, and `elwindui_core::ui::grid_cell_of`
/// assembles one of these from the two on demand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridCell {
    pub row: i32,
    pub column: i32,
}

/// Clamps a possibly out-of-range attached-property index into `0..track_count` — an empty
/// `row_definitions`/`column_definitions` is treated as a single implicit `Auto` track (see
/// `grid_resolve_track_sizes`/`grid_arrange`'s own `.max(1)` on `track_count`), so this never
/// divides by (or indexes into) zero.
fn clamp_track_index(index: i32, track_count: usize) -> usize {
    let last = track_count.max(1) - 1;
    (index.max(0) as usize).min(last)
}

/// Per-axis track sizes with `Star` tracks treated exactly like `Auto` (their own children's max
/// natural size) — used by `grid_resolve_track_sizes` when `available` is unconstrained on that
/// axis (no known final size to distribute "remaining space" from yet, so a `Star` track can only
/// report what its content actually needs, the same way WPF's own `Grid.MeasureOverride` treats `*`
/// columns when measured against infinite available space) but *not* for `grid_arrange`, which
/// needs `Star` tracks to start at `0.0` so leftover space can be computed and redistributed — see
/// `fixed_and_auto_track_sizes` for that variant.
fn natural_track_sizes(defs: &[GridLength], indices: &[usize], dims: &[f32]) -> Vec<f32> {
    let n = defs.len().max(1);
    let mut sizes = vec![0.0_f32; n];
    for (i, &d) in defs.iter().enumerate() {
        if let GridLength::Fixed(v) = d {
            sizes[i] = v;
        }
    }
    for (&idx, &dim) in indices.iter().zip(dims) {
        if !matches!(defs.get(idx), Some(GridLength::Fixed(_))) {
            sizes[idx] = sizes[idx].max(dim);
        }
    }
    sizes
}

/// Per-axis track sizes for `grid_arrange`'s first pass: `Fixed` tracks take their literal value,
/// `Auto` tracks take their own children's max natural size, `Star` tracks are left at `0.0` to be
/// filled in afterward by `distribute_star` once the remaining space is known.
fn fixed_and_auto_track_sizes(defs: &[GridLength], indices: &[usize], dims: &[f32]) -> Vec<f32> {
    let n = defs.len().max(1);
    let mut sizes = vec![0.0_f32; n];
    for (i, &d) in defs.iter().enumerate() {
        if let GridLength::Fixed(v) = d {
            sizes[i] = v;
        }
    }
    for (&idx, &dim) in indices.iter().zip(dims) {
        let is_auto = !matches!(
            defs.get(idx),
            Some(GridLength::Fixed(_)) | Some(GridLength::Star(_))
        );
        if is_auto {
            sizes[idx] = sizes[idx].max(dim);
        }
    }
    sizes
}

/// Distributes whatever space is left in `total_final` (after every `Fixed`/`Auto` track in
/// `sizes` has already taken its share) across `Star` tracks, proportional to their weights. A
/// no-op if there are no `Star` tracks at all (mirrors WPF: content simply doesn't stretch to fill
/// without at least one `*` track).
fn constraint_at(constraints: &[GridTrackConstraint], index: usize) -> (f32, f32) {
    constraints
        .get(index)
        .copied()
        .unwrap_or_default()
        .effective()
}

fn clamp_non_star_sizes(
    defs: &[GridLength],
    sizes: &mut [f32],
    constraints: &[GridTrackConstraint],
) {
    for (index, size) in sizes.iter_mut().enumerate() {
        if matches!(defs.get(index), Some(GridLength::Star(_))) {
            continue;
        }
        let (min, max) = constraint_at(constraints, index);
        *size = if size.is_nan() {
            min
        } else {
            size.max(min).min(max)
        };
    }
}

fn clamp_star_sizes(defs: &[GridLength], sizes: &mut [f32], constraints: &[GridTrackConstraint]) {
    for (index, size) in sizes.iter_mut().enumerate() {
        if !matches!(defs.get(index), Some(GridLength::Star(_))) {
            continue;
        }
        let (min, max) = constraint_at(constraints, index);
        *size = if size.is_nan() {
            min
        } else {
            size.max(min).min(max)
        };
    }
}

fn distribute_star_constrained(
    defs: &[GridLength],
    sizes: &mut [f32],
    total_final: f32,
    constraints: &[GridTrackConstraint],
) {
    // WinUI `DistributeStarSpace`: a zero-weight Star track takes its effective min, and that
    // space is no longer available to the weighted Star tracks.
    for (index, definition) in defs.iter().enumerate() {
        if let GridLength::Star(weight) = definition
            && !(weight.is_finite() && *weight > 0.0)
        {
            sizes[index] = constraint_at(constraints, index).0;
        }
    }
    let used: f32 = sizes.iter().sum();
    let mut remaining = (total_final - used).max(0.0);
    let mut active: Vec<usize> = defs
        .iter()
        .enumerate()
        .filter_map(|(index, definition)| match definition {
            GridLength::Star(weight) if weight.is_finite() && *weight > 0.0 => Some(index),
            _ => None,
        })
        .collect();

    while !active.is_empty() {
        let total_weight: f32 = active
            .iter()
            .filter_map(|&index| match defs[index] {
                GridLength::Star(weight) => Some(weight),
                _ => None,
            })
            .sum();
        if !total_weight.is_finite() || total_weight <= 0.0 {
            break;
        }

        let mut min_violations = Vec::new();
        for &index in &active {
            let GridLength::Star(weight) = defs[index] else {
                continue;
            };
            let provisional = remaining * (weight / total_weight);
            let (min, _) = constraint_at(constraints, index);
            if provisional < min {
                min_violations.push((index, min));
            }
        }

        if !min_violations.is_empty() {
            let frozen_size: f32 = min_violations.iter().map(|(_, size)| *size).sum();
            for (index, size) in min_violations {
                sizes[index] = size;
                active.retain(|candidate| *candidate != index);
            }
            remaining = (remaining - frozen_size).max(0.0);
            continue;
        }

        let mut max_violations = Vec::new();
        for &index in &active {
            let GridLength::Star(weight) = defs[index] else {
                continue;
            };
            let provisional = remaining * (weight / total_weight);
            let (_, max) = constraint_at(constraints, index);
            if provisional > max {
                max_violations.push((index, max));
            }
        }

        if max_violations.is_empty() {
            for &index in &active {
                let GridLength::Star(weight) = defs[index] else {
                    continue;
                };
                sizes[index] = remaining * (weight / total_weight);
            }
            break;
        }

        let frozen_size: f32 = max_violations.iter().map(|(_, size)| *size).sum();
        for (index, size) in max_violations {
            sizes[index] = size;
            active.retain(|candidate| *candidate != index);
        }
        remaining = (remaining - frozen_size).max(0.0);
    }
}

fn prefix_offsets(sizes: &[f32]) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(sizes.len());
    let mut cursor = 0.0_f32;
    for &s in sizes {
        offsets.push(cursor);
        cursor += s;
    }
    offsets
}

/// The effective sizing kind of one Grid track during Measure (WinUI `GetEffectiveUnitType`): a
/// missing definition is an implicit `Auto` track, and a `Star` track on an axis measured with
/// infinite space is treated as `Auto` (WinUI `treatStarAsAuto`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum MeasureTrackKind {
    Auto,
    Fixed,
    Star(f32),
}

/// One track's Measure state, mirroring WinUI's `CDefinitionBase`: `min` is the effective min size
/// (raised by measured cells), `size` the size a cell in this track is measured with (Fixed: the
/// clamped fixed size; Star: the resolved star size).
#[derive(Clone, Copy, Debug)]
struct MeasureTrack {
    kind: MeasureTrackKind,
    min: f32,
    size: f32,
    user_max: f32,
}

fn validate_measure_tracks(
    defs: &[GridLength],
    constraints: &[GridTrackConstraint],
    treat_star_as_auto: bool,
) -> Vec<MeasureTrack> {
    (0..defs.len().max(1))
        .map(|index| {
            let (user_min, user_max) = constraint_at(constraints, index);
            match defs.get(index) {
                Some(GridLength::Fixed(value)) => {
                    let size = user_min.max(value.min(user_max));
                    MeasureTrack {
                        kind: MeasureTrackKind::Fixed,
                        min: size,
                        size,
                        user_max,
                    }
                }
                Some(GridLength::Star(weight)) if !treat_star_as_auto => MeasureTrack {
                    kind: MeasureTrackKind::Star(*weight),
                    min: user_min,
                    size: user_min,
                    user_max,
                },
                _ => MeasureTrack {
                    kind: MeasureTrackKind::Auto,
                    min: user_min,
                    size: user_min,
                    user_max,
                },
            }
        })
        .collect()
}

/// WinUI `ResolveStar`: non-Star tracks take their Fixed size or their Auto effective min, and the
/// Star tracks share what remains of `available` by weight, never below their effective min nor
/// above their max.
fn resolve_star_tracks(tracks: &mut [MeasureTrack], available: f32) {
    let taken: f32 = tracks
        .iter()
        .map(|track| match track.kind {
            MeasureTrackKind::Star(_) => 0.0,
            MeasureTrackKind::Fixed => track.size,
            MeasureTrackKind::Auto => track.min,
        })
        .sum();
    let stars: Vec<StarDefinition> = tracks
        .iter()
        .enumerate()
        .filter_map(|(index, track)| match track.kind {
            MeasureTrackKind::Star(weight) => Some(StarDefinition {
                index,
                weight,
                effective_min: track.min,
                user_max: track.user_max,
            }),
            _ => None,
        })
        .collect();
    let mut sizes: Vec<f32> = tracks.iter().map(|track| track.size).collect();
    distribute_star_space(&stars, available - taken, &mut sizes);
    for star in &stars {
        tracks[star.index].size = sizes[star.index];
    }
}

/// `GRID_STARVALUE_MAX` of WinUI's `Grid.h`: star weights and max/weight ratios are clipped to it
/// so their sums cannot overflow.
const GRID_STARVALUE_MAX: f32 = f32::MAX / u32::MAX as f32 - 1.0;

/// One Star definition for [`distribute_star_space`].
struct StarDefinition {
    index: usize,
    weight: f32,
    effective_min: f32,
    user_max: f32,
}

/// WinUI `CGrid::DistributeStarSpace`, shared by Measure (`ResolveStar`) and Arrange
/// (`SetFinalSize`). The Star definitions are visited in a stable order by ascending
/// max-size-to-weight ratio (`SortDefinitionsForStarSizeDistribution`); each takes its weight's
/// share of what is still available, never below its effective min nor above its user max. A
/// zero-weight definition takes its effective min. Writes each resolved size into `sizes` at its
/// track index and returns their sum.
fn distribute_star_space(stars: &[StarDefinition], available: f32, sizes: &mut [f32]) -> f32 {
    let mut order: Vec<(usize, f32, f32)> = stars
        .iter()
        .enumerate()
        .map(|(position, star)| {
            let weight = if star.weight.is_finite() && star.weight >= f32::EPSILON {
                star.weight.min(GRID_STARVALUE_MAX)
            } else {
                0.0
            };
            let cache = if weight == 0.0 {
                0.0
            } else {
                GRID_STARVALUE_MAX.min(star.effective_min.max(star.user_max)) / weight
            };
            (position, weight, cache)
        })
        .collect();
    order.sort_by(|left, right| {
        left.2
            .partial_cmp(&right.2)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut remaining_weights = vec![0.0_f32; order.len()];
    let mut sum = 0.0_f32;
    for (slot, &(_, weight, _)) in order.iter().enumerate().rev() {
        sum += weight;
        remaining_weights[slot] = sum;
    }
    let mut total = 0.0_f32;
    for (slot, &(position, weight, _)) in order.iter().enumerate() {
        let star = &stars[position];
        let resolved = if weight == 0.0 {
            star.effective_min
        } else {
            let share = (available - total).max(0.0) * (weight / remaining_weights[slot]);
            star.effective_min.max(share.min(star.user_max))
        };
        sizes[star.index] = resolved;
        total += resolved;
    }
    total
}

/// The available size a cell is measured with on one axis (WinUI `MeasureCell`): infinity for an
/// Auto track, otherwise the track's Fixed or resolved Star size.
fn measure_cell_extent(track: &MeasureTrack) -> f32 {
    match track.kind {
        MeasureTrackKind::Auto => f32::INFINITY,
        MeasureTrackKind::Fixed | MeasureTrackKind::Star(_) => track.size,
    }
}

/// A measured cell raises its track's effective min (WinUI `UpdateEffectiveMinSize`) to its
/// DesiredSize. WinUI's `CUIElement::Measure` clamps a DesiredSize to the available size, so the
/// raise is capped by the extent the cell was measured with: a Star cell never raises its track
/// beyond the resolved Star size, and a Fixed track keeps its size.
fn raise_track_min(track: &mut MeasureTrack, desired: f32, available: f32) {
    let desired = desired.min(available);
    if track.kind != MeasureTrackKind::Fixed && desired.is_finite() {
        track.min = track.min.max(desired);
    }
}

/// The result of [`grid_measure`]: the Grid's inner desired size (spacing excluded), which is the
/// sum of every track's effective min size on each axis, and those effective min sizes. As in
/// WinUI, where each `CDefinitionBase` keeps its `EffectiveMinSize` from Measure to Arrange, the
/// Grid retains them for [`grid_arrange_track_sizes_from_measure`].
#[derive(Clone, Debug, PartialEq)]
pub struct GridMeasureResult {
    pub desired: Size,
    pub row_min_sizes: Vec<f32>,
    pub column_min_sizes: Vec<f32>,
}

/// `Grid::measure_override`, following WinUI `CGrid::MeasureOverride`. `available` excludes
/// spacing. `measure(child_index, available)` measures one child and returns its DesiredSize.
///
/// Cells are grouped by track kinds (row × column): group 1 = non-Star × non-Star, group 2 =
/// Star × Auto, group 3 = non-Star × Star, group 4 = Star × Star or Fixed. Group 1 is measured
/// first and group 4 last. Without an Auto-row × Star-column cell, Star rows are resolved, then
/// group 2 is measured, then Star columns are resolved and group 3 is measured. With such a cell
/// and group-2 cells present (WinUI's cyclic case), group 2 is measured with infinite height
/// (widths only), Star columns are resolved, group 3 is measured, Star rows are resolved, and
/// group 2 is measured again ignoring widths. Only group-2 cells can be measured twice.
pub fn grid_measure(
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    available: Size,
    row_constraints: &[GridTrackConstraint],
    column_constraints: &[GridTrackConstraint],
    measure: &mut dyn FnMut(usize, Size) -> Size,
) -> GridMeasureResult {
    let mut row_tracks =
        validate_measure_tracks(rows, row_constraints, available.height.is_infinite());
    let mut column_tracks =
        validate_measure_tracks(columns, column_constraints, available.width.is_infinite());
    let placements: Vec<(usize, usize)> = cells
        .iter()
        .map(|cell| {
            (
                clamp_track_index(cell.row, row_tracks.len()),
                clamp_track_index(cell.column, column_tracks.len()),
            )
        })
        .collect();
    let is_star = |track: &MeasureTrack| matches!(track.kind, MeasureTrackKind::Star(_));
    let mut groups: [Vec<usize>; 4] = Default::default();
    let mut auto_row_and_star_column = false;
    for (index, &(row, column)) in placements.iter().enumerate() {
        let row_track = &row_tracks[row];
        let column_track = &column_tracks[column];
        let group = if !is_star(row_track) {
            if row_track.kind == MeasureTrackKind::Auto && is_star(column_track) {
                auto_row_and_star_column = true;
            }
            if is_star(column_track) { 2 } else { 0 }
        } else if column_track.kind == MeasureTrackKind::Auto {
            1
        } else {
            3
        };
        groups[group].push(index);
    }
    let has_star_rows = row_tracks.iter().any(is_star);
    let has_star_columns = column_tracks.iter().any(is_star);

    let mut measure_group = |group: &[usize],
                             row_tracks: &mut [MeasureTrack],
                             column_tracks: &mut [MeasureTrack],
                             ignore_column_desired: bool,
                             force_row_to_infinity: bool| {
        for &index in group {
            let (row, column) = placements[index];
            let cell_available = Size {
                width: measure_cell_extent(&column_tracks[column]),
                height: if force_row_to_infinity {
                    f32::INFINITY
                } else {
                    measure_cell_extent(&row_tracks[row])
                },
            };
            let desired = measure(index, cell_available);
            if !ignore_column_desired {
                raise_track_min(
                    &mut column_tracks[column],
                    desired.width,
                    cell_available.width,
                );
            }
            if !force_row_to_infinity {
                raise_track_min(&mut row_tracks[row], desired.height, cell_available.height);
            }
        }
    };

    measure_group(
        &groups[0],
        &mut row_tracks,
        &mut column_tracks,
        false,
        false,
    );
    if !auto_row_and_star_column {
        if has_star_rows {
            resolve_star_tracks(&mut row_tracks, available.height);
        }
        measure_group(
            &groups[1],
            &mut row_tracks,
            &mut column_tracks,
            false,
            false,
        );
        if has_star_columns {
            resolve_star_tracks(&mut column_tracks, available.width);
        }
        measure_group(
            &groups[2],
            &mut row_tracks,
            &mut column_tracks,
            false,
            false,
        );
    } else if groups[1].is_empty() {
        if has_star_columns {
            resolve_star_tracks(&mut column_tracks, available.width);
        }
        measure_group(
            &groups[2],
            &mut row_tracks,
            &mut column_tracks,
            false,
            false,
        );
        if has_star_rows {
            resolve_star_tracks(&mut row_tracks, available.height);
        }
    } else {
        measure_group(&groups[1], &mut row_tracks, &mut column_tracks, false, true);
        if has_star_columns {
            resolve_star_tracks(&mut column_tracks, available.width);
        }
        measure_group(
            &groups[2],
            &mut row_tracks,
            &mut column_tracks,
            false,
            false,
        );
        if has_star_rows {
            resolve_star_tracks(&mut row_tracks, available.height);
        }
        measure_group(&groups[1], &mut row_tracks, &mut column_tracks, true, false);
    }
    measure_group(
        &groups[3],
        &mut row_tracks,
        &mut column_tracks,
        false,
        false,
    );

    GridMeasureResult {
        desired: Size {
            width: column_tracks.iter().map(|track| track.min).sum(),
            height: row_tracks.iter().map(|track| track.min).sum(),
        },
        row_min_sizes: row_tracks.iter().map(|track| track.min).collect(),
        column_min_sizes: column_tracks.iter().map(|track| track.min).collect(),
    }
}

/// `Grid::measure_override`'s first-pass measurement constraint for each child: a `Fixed` track
/// measures its own child at the fixed size; an `Auto`/`Star` track measures unconstrained so the
/// child's own natural size is exactly what comes back to resolve the track (mirrors
/// `HorizontalLayout`/`VerticalLayout`'s own main-axis-unconstrained fix — see that fix's own doc
/// comment). One entry per `cells`/child, same order — `cells` is `Grid`'s per-child
/// `Grid::row`/`Grid::column` attached-property values (`elwindui_core::ui::grid_cell_of`).
pub fn grid_measure_pass1_available(
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
) -> Vec<Size> {
    let axis_available = |def: Option<&GridLength>| match def {
        Some(GridLength::Fixed(v)) => *v,
        _ => f32::INFINITY,
    };
    cells
        .iter()
        .map(|c| Size {
            width: axis_available(columns.get(clamp_track_index(c.column, columns.len()))),
            height: axis_available(rows.get(clamp_track_index(c.row, rows.len()))),
        })
        .collect()
}

/// Resolves every row's/column's actual size for `Grid::measure_override`, given `pass1_sizes` (the
/// children's own sizes when measured per `grid_measure_pass1_available`): `Fixed` as given, `Auto`
/// from `pass1_sizes`' natural sizes, `Star` from whatever `available` has left over on that axis —
/// or, if `available` is unconstrained (infinite) on that axis, `Star` falls back to natural sizing
/// like `Auto`, since there's no concrete final size yet to distribute (`natural_track_sizes`
/// already implements exactly that fallback). Returns `(row_sizes, col_sizes)`.
pub fn grid_resolve_track_sizes(
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    pass1_sizes: &[Size],
    available: Size,
) -> (Vec<f32>, Vec<f32>) {
    grid_resolve_track_sizes_with_constraints(
        rows,
        columns,
        cells,
        pass1_sizes,
        available,
        &[],
        &[],
    )
}

pub fn grid_resolve_track_sizes_with_constraints(
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    pass1_sizes: &[Size],
    available: Size,
    row_constraints: &[GridTrackConstraint],
    column_constraints: &[GridTrackConstraint],
) -> (Vec<f32>, Vec<f32>) {
    let row_indices: Vec<usize> = cells
        .iter()
        .map(|c| clamp_track_index(c.row, rows.len()))
        .collect();
    let col_indices: Vec<usize> = cells
        .iter()
        .map(|c| clamp_track_index(c.column, columns.len()))
        .collect();
    let heights: Vec<f32> = pass1_sizes.iter().map(|s| s.height).collect();
    let widths: Vec<f32> = pass1_sizes.iter().map(|s| s.width).collect();

    let row_sizes = if available.height.is_finite() {
        let mut sizes = fixed_and_auto_track_sizes(rows, &row_indices, &heights);
        clamp_non_star_sizes(rows, &mut sizes, row_constraints);
        distribute_star_constrained(rows, &mut sizes, available.height, row_constraints);
        sizes
    } else {
        let mut sizes = natural_track_sizes(rows, &row_indices, &heights);
        clamp_non_star_sizes(rows, &mut sizes, row_constraints);
        clamp_star_sizes(rows, &mut sizes, row_constraints);
        sizes
    };
    let col_sizes = if available.width.is_finite() {
        let mut sizes = fixed_and_auto_track_sizes(columns, &col_indices, &widths);
        clamp_non_star_sizes(columns, &mut sizes, column_constraints);
        distribute_star_constrained(columns, &mut sizes, available.width, column_constraints);
        sizes
    } else {
        let mut sizes = natural_track_sizes(columns, &col_indices, &widths);
        clamp_non_star_sizes(columns, &mut sizes, column_constraints);
        clamp_star_sizes(columns, &mut sizes, column_constraints);
        sizes
    };
    (row_sizes, col_sizes)
}

/// `Grid::measure_override`'s second-pass measurement constraint for each child, once
/// `grid_resolve_track_sizes` has resolved every row's/column's actual size: the second pass of a
/// real two-pass Grid algorithm, so each child's own `measured_size()` afterward reflects the cell
/// size it will actually occupy (matters for wrapping/auto-sizing content) rather than the first
/// pass's Auto/Star-unconstrained probe size. One entry per `cells`/child, same order.
pub fn grid_pass2_available(
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    row_sizes: &[f32],
    col_sizes: &[f32],
) -> Vec<Size> {
    cells
        .iter()
        .map(|c| {
            let row = clamp_track_index(c.row, rows.len());
            let col = clamp_track_index(c.column, columns.len());
            Size {
                width: col_sizes[col],
                height: row_sizes[row],
            }
        })
        .collect()
}

/// Pure `Grid` arrangement math (see `stack_arrange`'s own doc comment on why this is a free
/// function, independent of any backend): resolves `Fixed`/`Auto` track sizes first, distributes
/// any space `final_size` has left over across `Star` tracks (`distribute_star`), then places each
/// child at its (clamped) `GridCell`'s row/column offset. One child per cell — no spanning yet.
pub fn grid_arrange_track_sizes(
    final_size: Size,
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    child_sizes: &[Size],
    row_constraints: &[GridTrackConstraint],
    column_constraints: &[GridTrackConstraint],
) -> (Vec<f32>, Vec<f32>) {
    let row_indices: Vec<usize> = cells
        .iter()
        .map(|c| clamp_track_index(c.row, rows.len()))
        .collect();
    let col_indices: Vec<usize> = cells
        .iter()
        .map(|c| clamp_track_index(c.column, columns.len()))
        .collect();
    let heights: Vec<f32> = child_sizes.iter().map(|s| s.height).collect();
    let widths: Vec<f32> = child_sizes.iter().map(|s| s.width).collect();

    let mut row_sizes = fixed_and_auto_track_sizes(rows, &row_indices, &heights);
    let mut col_sizes = fixed_and_auto_track_sizes(columns, &col_indices, &widths);
    clamp_non_star_sizes(rows, &mut row_sizes, row_constraints);
    clamp_non_star_sizes(columns, &mut col_sizes, column_constraints);
    distribute_star_constrained(rows, &mut row_sizes, final_size.height, row_constraints);
    distribute_star_constrained(
        columns,
        &mut col_sizes,
        final_size.width,
        column_constraints,
    );
    (row_sizes, col_sizes)
}

/// Grid Arrange track sizes from the effective min sizes retained by the last [`grid_measure`]
/// (WinUI `CGrid::SetFinalSize`): a non-Star track takes `max(effective min, min(user size, user
/// max))`, where an Auto track's user size is its effective min, so its effective min wins over a
/// smaller user max. A Fixed track's effective min is its user min, so it is its size clamped by
/// the user constraint. Star tracks share what remains of `final_size` by weight, never below
/// their effective min; a zero-weight Star track takes exactly its effective min.
///
/// Using the retained minima rather than the children's last DesiredSize matters when a cell was
/// measured twice (the cyclic group-2 case): WinUI sizes the Auto column from the first, width-
/// contributing measurement, not from the second one, whose width it ignores.
pub fn grid_arrange_track_sizes_from_measure(
    final_size: Size,
    rows: &[GridLength],
    columns: &[GridLength],
    row_min_sizes: &[f32],
    column_min_sizes: &[f32],
    row_constraints: &[GridTrackConstraint],
    column_constraints: &[GridTrackConstraint],
) -> (Vec<f32>, Vec<f32>) {
    fn axis(
        defs: &[GridLength],
        min_sizes: &[f32],
        final_size: f32,
        constraints: &[GridTrackConstraint],
    ) -> Vec<f32> {
        let count = defs.len().max(1);
        let retained_min = |index: usize| min_sizes.get(index).copied().unwrap_or(0.0);
        // Each track's size and effective min. A Fixed track's effective min is its size clamped
        // by the user constraint (WinUI `ValidateDefinitions`); an Auto track takes its effective
        // min, which wins over a smaller user max.
        let mut sizes = vec![0.0_f32; count];
        let mut minima = vec![0.0_f32; count];
        let mut stars = Vec::new();
        for index in 0..count {
            let (user_min, user_max) = constraint_at(constraints, index);
            match defs.get(index) {
                Some(GridLength::Fixed(value)) => {
                    let size = user_min.max(value.min(user_max));
                    sizes[index] = size;
                    minima[index] = size;
                }
                Some(GridLength::Star(weight)) => {
                    let effective_min = user_min.max(retained_min(index));
                    minima[index] = effective_min;
                    stars.push(StarDefinition {
                        index,
                        weight: *weight,
                        effective_min,
                        user_max,
                    });
                }
                _ => {
                    let effective_min = user_min.max(retained_min(index));
                    sizes[index] = effective_min;
                    minima[index] = effective_min;
                }
            }
        }
        let preferred: f32 = sizes.iter().sum();
        let total = preferred + distribute_star_space(&stars, final_size - preferred, &mut sizes);
        // WinUI: when the definitions exceed the final size, take the difference away, in a
        // stable order by ascending room above the effective min
        // (`SortDefinitionsForOverflowSizeDistribution`), never below a track's effective min.
        if final_size.is_finite() && total > final_size && (total - final_size).abs() > f32::EPSILON
        {
            let mut order: Vec<usize> = (0..count).collect();
            order.sort_by(|&left, &right| {
                (sizes[left] - minima[left])
                    .partial_cmp(&(sizes[right] - minima[right]))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut to_distribute = final_size - total;
            for (slot, &index) in order.iter().enumerate() {
                let size = sizes[index];
                let shrunk = (size + to_distribute / (count - slot) as f32)
                    .max(minima[index])
                    .min(size);
                to_distribute -= shrunk - size;
                sizes[index] = shrunk;
            }
        }
        sizes
    }
    (
        axis(rows, row_min_sizes, final_size.height, row_constraints),
        axis(
            columns,
            column_min_sizes,
            final_size.width,
            column_constraints,
        ),
    )
}

/// The cell rect of every child for resolved `row_sizes` / `col_sizes` (spacing excluded).
pub fn grid_cell_rects(
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    row_sizes: &[f32],
    col_sizes: &[f32],
) -> Vec<Rect> {
    let row_offsets = prefix_offsets(row_sizes);
    let col_offsets = prefix_offsets(col_sizes);
    cells
        .iter()
        .map(|cell| {
            let row = clamp_track_index(cell.row, rows.len());
            let column = clamp_track_index(cell.column, columns.len());
            Rect {
                x: col_offsets[column],
                y: row_offsets[row],
                width: col_sizes[column],
                height: row_sizes[row],
            }
        })
        .collect()
}

pub fn grid_arrange(
    final_size: Size,
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    child_sizes: &[Size],
) -> Vec<Rect> {
    grid_arrange_with_constraints(final_size, rows, columns, cells, child_sizes, &[], &[])
}

pub fn grid_arrange_with_constraints(
    final_size: Size,
    rows: &[GridLength],
    columns: &[GridLength],
    cells: &[GridCell],
    child_sizes: &[Size],
    row_constraints: &[GridTrackConstraint],
    column_constraints: &[GridTrackConstraint],
) -> Vec<Rect> {
    let (row_sizes, col_sizes) = grid_arrange_track_sizes(
        final_size,
        rows,
        columns,
        cells,
        child_sizes,
        row_constraints,
        column_constraints,
    );
    let row_indices: Vec<usize> = cells
        .iter()
        .map(|c| clamp_track_index(c.row, rows.len()))
        .collect();
    let col_indices: Vec<usize> = cells
        .iter()
        .map(|c| clamp_track_index(c.column, columns.len()))
        .collect();
    let row_offsets = prefix_offsets(&row_sizes);
    let col_offsets = prefix_offsets(&col_sizes);

    row_indices
        .iter()
        .zip(col_indices.iter())
        .map(|(&r, &c)| Rect {
            x: col_offsets[c],
            y: row_offsets[r],
            width: col_sizes[c],
            height: row_sizes[r],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: f32, height: f32) -> Size {
        Size { width, height }
    }

    #[test]
    fn horizontal_stack_places_children_left_to_right_with_spacing() {
        let sizes = [size(10.0, 20.0), size(30.0, 40.0)];
        let rects = stack_arrange(size(1000.0, 1000.0), Orientation::Horizontal, 5.0, &sizes);

        // Cross-axis (height) is now each child's *slot* spanning the full available height —
        // alignment/sizing within it is applied by `elwindui_core::ui`'s generic wrapper, not
        // this function — so both rects report `available`'s full height (1000), not their own
        // measured height.
        assert_eq!(
            rects[0],
            Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 1000.0
            }
        );
        assert_eq!(
            rects[1],
            Rect {
                x: 15.0,
                y: 0.0,
                width: 30.0,
                height: 1000.0
            }
        );
    }

    #[test]
    fn vertical_stack_places_children_top_to_bottom_with_spacing() {
        let sizes = [size(10.0, 20.0), size(30.0, 40.0)];
        let rects = stack_arrange(size(1000.0, 1000.0), Orientation::Vertical, 5.0, &sizes);

        assert_eq!(
            rects[0],
            Rect {
                x: 0.0,
                y: 0.0,
                width: 1000.0,
                height: 20.0
            }
        );
        assert_eq!(
            rects[1],
            Rect {
                x: 0.0,
                y: 25.0,
                width: 1000.0,
                height: 40.0
            }
        );
    }

    #[test]
    fn stack_natural_size_sums_main_axis_and_maxes_cross_axis() {
        let sizes = [size(10.0, 20.0), size(30.0, 40.0)];
        assert_eq!(
            stack_natural_size(Orientation::Horizontal, 5.0, &sizes),
            size(45.0, 40.0)
        );
        assert_eq!(
            stack_natural_size(Orientation::Vertical, 5.0, &sizes),
            size(30.0, 65.0)
        );
    }

    #[test]
    fn empty_children_yield_zero_natural_size_and_no_rects() {
        let rects = stack_arrange(size(100.0, 100.0), Orientation::Vertical, 5.0, &[]);
        assert!(rects.is_empty());
        assert_eq!(
            stack_natural_size(Orientation::Vertical, 5.0, &[]),
            size(0.0, 0.0)
        );
    }

    #[test]
    fn align_within_stretch_fills_the_slot_on_that_axis() {
        let slot = Rect {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 50.0,
        };
        let desired = size(10.0, 10.0);
        let rect = align_within(
            slot,
            desired,
            HorizontalAlignment::Stretch,
            VerticalAlignment::Stretch,
        );
        assert_eq!(rect, slot);
    }

    #[test]
    fn align_within_start_top_keeps_desired_size_at_the_leading_edge() {
        let slot = Rect {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 50.0,
        };
        let desired = size(10.0, 10.0);
        let rect = align_within(
            slot,
            desired,
            HorizontalAlignment::Left,
            VerticalAlignment::Top,
        );
        assert_eq!(
            rect,
            Rect {
                x: 10.0,
                y: 20.0,
                width: 10.0,
                height: 10.0
            }
        );
    }

    #[test]
    fn align_within_center_centers_desired_size_within_the_slot() {
        let slot = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let desired = size(20.0, 10.0);
        let rect = align_within(
            slot,
            desired,
            HorizontalAlignment::Center,
            VerticalAlignment::Center,
        );
        assert_eq!(
            rect,
            Rect {
                x: 40.0,
                y: 45.0,
                width: 20.0,
                height: 10.0
            }
        );
    }

    #[test]
    fn align_within_end_bottom_anchors_desired_size_at_the_trailing_edge() {
        let slot = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let desired = size(20.0, 10.0);
        let rect = align_within(
            slot,
            desired,
            HorizontalAlignment::Right,
            VerticalAlignment::Bottom,
        );
        assert_eq!(
            rect,
            Rect {
                x: 80.0,
                y: 90.0,
                width: 20.0,
                height: 10.0
            }
        );
    }

    #[test]
    fn apply_size_constraints_clamps_only_the_bounds_that_are_set() {
        let s = size(50.0, 5.0);
        assert_eq!(
            apply_size_constraints(s, Some(100.0), None, None, Some(4.0)),
            size(100.0, 4.0)
        );
        assert_eq!(
            apply_size_constraints(s, None, Some(20.0), None, None),
            size(20.0, 5.0)
        );
        assert_eq!(apply_size_constraints(s, None, None, None, None), s);
    }

    #[test]
    fn margin_helpers_shrink_and_grow_symmetrically() {
        let s = size(100.0, 50.0);
        assert_eq!(shrink_by_margin(s, 10.0), size(80.0, 30.0));
        assert_eq!(grow_by_margin(shrink_by_margin(s, 10.0), 10.0), s);

        let r = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 50.0,
        };
        assert_eq!(
            shrink_rect_by_margin(r, 10.0),
            Rect {
                x: 10.0,
                y: 10.0,
                width: 80.0,
                height: 30.0
            }
        );
    }

    fn cell(row: i32, column: i32) -> GridCell {
        GridCell { row, column }
    }

    #[test]
    fn grid_arrange_places_fixed_and_auto_tracks_by_their_own_size() {
        // 2 columns (Fixed(100), Auto) x 1 row (Auto). Column 1 (Auto) sizes to its widest child.
        let rows = [GridLength::Auto];
        let columns = [GridLength::Fixed(100.0), GridLength::Auto];
        let cells = [cell(0, 0), cell(0, 1)];
        let sizes = [size(10.0, 20.0), size(30.0, 40.0)];

        let rects = grid_arrange(size(1000.0, 1000.0), &rows, &columns, &cells, &sizes);
        assert_eq!(
            rects[0],
            Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 40.0
            }
        );
        assert_eq!(
            rects[1],
            Rect {
                x: 100.0,
                y: 0.0,
                width: 30.0,
                height: 40.0
            }
        );
    }

    #[test]
    fn grid_arrange_distributes_remaining_space_across_star_columns_by_weight() {
        // Fixed(100) + Star(1) + Star(2), final width 1000 -> remaining 900 split 1:2 -> 300/600.
        let rows = [GridLength::Auto];
        let columns = [
            GridLength::Fixed(100.0),
            GridLength::Star(1.0),
            GridLength::Star(2.0),
        ];
        let cells = [cell(0, 0), cell(0, 1), cell(0, 2)];
        let sizes = [size(5.0, 5.0), size(5.0, 5.0), size(5.0, 5.0)];

        let rects = grid_arrange(size(1000.0, 50.0), &rows, &columns, &cells, &sizes);
        assert_eq!(rects[0].width, 100.0);
        assert_eq!(rects[1].width, 300.0);
        assert_eq!(rects[2].width, 600.0);
        assert_eq!(rects[1].x, 100.0);
        assert_eq!(rects[2].x, 400.0);
    }

    #[test]
    fn grid_arrange_clamps_out_of_range_cell_indices_to_the_last_track() {
        let rows = [GridLength::Auto, GridLength::Auto];
        let columns = [GridLength::Auto];
        let cells = [cell(99, 0)];
        let sizes = [size(10.0, 10.0)];

        let rects = grid_arrange(size(100.0, 100.0), &rows, &columns, &cells, &sizes);
        assert_eq!(
            rects[0].y, 0.0,
            "single non-empty row still lands at offset 0 after clamping"
        );
    }

    #[test]
    fn grid_resolve_track_sizes_treats_star_as_auto_when_available_is_unconstrained() {
        let rows = [GridLength::Auto];
        let columns = [GridLength::Fixed(50.0), GridLength::Star(1.0)];
        let cells = [cell(0, 0), cell(0, 1)];
        let sizes = [size(10.0, 20.0), size(30.0, 40.0)];

        // Fixed column reports its literal 50; Star column, measured with no known final size
        // (available is unconstrained here), reports its own content's natural width (30) — same
        // treatment as an Auto column would get.
        let (row_sizes, col_sizes) = grid_resolve_track_sizes(
            &rows,
            &columns,
            &cells,
            &sizes,
            size(f32::INFINITY, f32::INFINITY),
        );
        assert_eq!(row_sizes, vec![40.0]);
        assert_eq!(col_sizes, vec![50.0, 30.0]);
    }

    #[test]
    fn grid_empty_rows_and_columns_are_treated_as_a_single_implicit_auto_track() {
        let cells = [cell(0, 0), cell(0, 0)];
        let sizes = [size(10.0, 20.0), size(30.0, 5.0)];
        let (row_sizes, col_sizes) =
            grid_resolve_track_sizes(&[], &[], &cells, &sizes, size(f32::INFINITY, f32::INFINITY));
        assert_eq!((col_sizes[0], row_sizes[0]), (30.0, 20.0));

        let rects = grid_arrange(size(100.0, 100.0), &[], &[], &cells, &sizes);
        assert_eq!(
            rects[0],
            Rect {
                x: 0.0,
                y: 0.0,
                width: 30.0,
                height: 20.0
            }
        );
        assert_eq!(
            rects[1], rects[0],
            "both children share the single implicit cell"
        );
    }

    #[test]
    fn grid_track_constraints_normalize_invalid_values() {
        assert_eq!(
            GridTrackConstraint {
                min: Some(-5.0),
                max: Some(-2.0),
            }
            .effective(),
            (0.0, 0.0)
        );
        assert_eq!(
            GridTrackConstraint {
                min: Some(20.0),
                max: Some(10.0),
            }
            .effective(),
            (20.0, 20.0)
        );
        assert_eq!(
            GridTrackConstraint {
                min: Some(f32::NAN),
                max: Some(f32::INFINITY),
            }
            .effective(),
            (0.0, f32::INFINITY)
        );
    }

    #[test]
    fn constrained_fixed_and_auto_tracks_are_clamped() {
        let cells = [cell(0, 0), cell(0, 1)];
        let children = [size(1.0, 10.0), size(20.0, 10.0)];
        let (_, columns) = grid_arrange_track_sizes(
            size(100.0, 50.0),
            &[GridLength::Fixed(20.0)],
            &[GridLength::Fixed(50.0), GridLength::Auto],
            &cells,
            &children,
            &[],
            &[
                GridTrackConstraint {
                    min: Some(60.0),
                    max: Some(80.0),
                },
                GridTrackConstraint {
                    min: Some(30.0),
                    max: Some(40.0),
                },
            ],
        );
        assert_eq!(columns, vec![60.0, 30.0]);
    }

    #[test]
    fn constrained_star_tracks_use_iterative_water_filling() {
        let cells = [cell(0, 0), cell(0, 1), cell(0, 2)];
        let children = [size(0.0, 0.0); 3];
        let (_, columns) = grid_arrange_track_sizes(
            size(100.0, 20.0),
            &[GridLength::Fixed(20.0)],
            &[
                GridLength::Star(1.0),
                GridLength::Star(2.0),
                GridLength::Star(1.0),
            ],
            &cells,
            &children,
            &[],
            &[
                GridTrackConstraint {
                    min: Some(30.0),
                    max: None,
                },
                GridTrackConstraint {
                    min: None,
                    max: Some(20.0),
                },
                GridTrackConstraint::default(),
            ],
        );
        assert_eq!(columns, vec![30.0, 20.0, 50.0]);
    }

    #[test]
    fn constrained_star_minima_overflow_available_space() {
        let cells = [cell(0, 0), cell(0, 1)];
        let children = [size(0.0, 0.0); 2];
        let (_, columns) = grid_arrange_track_sizes(
            size(100.0, 20.0),
            &[GridLength::Fixed(20.0)],
            &[GridLength::Star(1.0), GridLength::Star(1.0)],
            &cells,
            &children,
            &[],
            &[
                GridTrackConstraint {
                    min: Some(60.0),
                    max: None,
                },
                GridTrackConstraint {
                    min: Some(60.0),
                    max: None,
                },
            ],
        );
        assert_eq!(columns, vec![60.0, 60.0]);
    }

    #[test]
    fn constrained_star_minimum_is_recomputed_before_maximum_freezing() {
        let cells = [cell(0, 0), cell(0, 1)];
        let children = [size(0.0, 0.0); 2];
        let (_, columns) = grid_arrange_track_sizes(
            size(100.0, 20.0),
            &[GridLength::Fixed(20.0)],
            &[GridLength::Star(1.0), GridLength::Star(10.0)],
            &cells,
            &children,
            &[],
            &[
                GridTrackConstraint {
                    min: Some(60.0),
                    max: None,
                },
                GridTrackConstraint {
                    min: None,
                    max: Some(80.0),
                },
            ],
        );

        assert_eq!(columns, vec![60.0, 40.0]);
        assert_eq!(columns.iter().sum::<f32>(), 100.0);
    }

    #[test]
    fn constrained_star_maximum_redistributes_remaining_space() {
        let cells = [cell(0, 0), cell(0, 1)];
        let children = [size(0.0, 0.0); 2];
        let (_, columns) = grid_arrange_track_sizes(
            size(100.0, 20.0),
            &[GridLength::Fixed(20.0)],
            &[GridLength::Star(1.0), GridLength::Star(1.0)],
            &cells,
            &children,
            &[],
            &[
                GridTrackConstraint {
                    min: None,
                    max: Some(20.0),
                },
                GridTrackConstraint::default(),
            ],
        );

        assert_eq!(columns, vec![20.0, 80.0]);
    }

    #[test]
    fn constrained_star_maxima_leave_residual_space_unused() {
        let cells = [cell(0, 0), cell(0, 1)];
        let children = [size(0.0, 0.0); 2];
        let (_, columns) = grid_arrange_track_sizes(
            size(100.0, 20.0),
            &[GridLength::Fixed(20.0)],
            &[GridLength::Star(1.0), GridLength::Star(1.0)],
            &cells,
            &children,
            &[],
            &[
                GridTrackConstraint {
                    min: None,
                    max: Some(30.0),
                },
                GridTrackConstraint {
                    min: None,
                    max: Some(30.0),
                },
            ],
        );
        assert_eq!(columns, vec![30.0, 30.0]);
    }
}
