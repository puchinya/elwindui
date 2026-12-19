# Layout design

Related specification: [`../../specs/ui_spec.md`](../../specs/ui_spec.md).

## Pipeline

Layout is a two-pass process:

1. `measure(available)` computes `DesiredSize` from local constraints and measured children.
2. `arrange(final_rect)` assigns the final bounds and child offsets.

Common width, height, alignment, margin, visibility, min/max, and container rules are applied around element-specific `measure_override` / `arrange_override` behavior. Rendering consumes arranged bounds and does not perform layout.

During Arrange, explicit width and height constrain the element's own arranged size without
shrinking the parent-assigned slot. Alignment positions that size within the remaining slot;
explicit size combined with `Stretch` uses leading-edge placement (`Left` / `Top`) on that axis.

## Constraints

An unconstrained axis is represented explicitly rather than by an arbitrary large number. `ScrollView` measures content without the viewport constraint on scrollable axes while constraining the cross axis. Native measurement adapters translate this contract into each toolkit's natural-size mechanism.

Arrange may set explicit native width/height for positioning. A backend whose native measure caches those arranged values must clear them back to its `Auto` sentinel before the next natural measurement.

## Grid measurement

`Grid::measure_override` follows WinUI `CGrid::MeasureOverride` (`crate::layout::grid_measure`).

- A missing definition is an implicit Auto track. On an axis measured with infinite space, Star
  tracks are treated as Auto.
- Each track starts with an effective min size: its constraint `min`, or for a Fixed track its
  size clamped by the constraint. Every measured cell raises its track's effective min to its
  DesiredSize, capped by the size the cell was measured with, because WinUI
  `CLayoutElement::MeasureCore` clamps a DesiredSize to the available size. A Star cell therefore
  never raises its track beyond the resolved Star size, and Fixed tracks keep their size.
- A cell is measured with infinity on an Auto axis, the Fixed size on a Fixed axis, and the
  resolved size on a Star axis. Star tracks are resolved from what remains after Fixed sizes and
  Auto effective mins, never below their effective min or above their max.
- Cells are grouped by row × column kind: group 1 = non-Star × non-Star, group 2 = Star × Auto,
  group 3 = non-Star × Star, group 4 = Star × (Star or Fixed). Group 1 is measured first and group
  4 last. Without an Auto-row × Star-column cell, Star rows are resolved, then group 2 is measured,
  then Star columns are resolved and group 3 is measured. With such a cell and group-2 cells
  present (the cyclic case), group 2 is measured with infinite height (contributing widths only),
  Star columns are resolved, group 3 is measured, Star rows are resolved, and group 2 is measured
  again without contributing widths. Only group-2 cells can be measured twice; every other cell is
  measured once.
- The Grid's DesiredSize is the sum of its tracks' effective min sizes plus spacing, Star tracks
  included. A Star Grid therefore reports its content size, and fills its slot only when its
  parent stretches it.

Arrange resolves tracks from the final size and the effective min sizes the last Measure
retained, as WinUI `CGrid::SetFinalSize` reads each definition's `EffectiveMinSize`: Fixed tracks
take their size, Auto tracks their effective min, and Star tracks share the remainder by weight,
never below their effective min. User min/max constraints clamp non-Star tracks. Reading the
retained minima rather than the children's latest DesiredSize matters for a cyclic group-2 cell:
its Auto column keeps the width of the first, width-contributing measurement, not the second one,
whose width Measure ignores. A Grid without a Measure result for its current definitions falls
back to the children's DesiredSize.

Star space follows WinUI `DistributeStarSpace` in both Measure and Arrange: Star tracks are
visited in a stable order of ascending max-size-to-weight ratio, each takes its weight's share of
what remains, clamped to its effective min and user max, and a zero-weight Star takes its
effective min. When the tracks then exceed the final size, Arrange takes the difference away in a
stable order of ascending room above the effective min
(`SortDefinitionsForOverflowSizeDistribution`), never below a track's effective min. A Fixed
track's effective min is its clamped size and an Auto track sits at its effective min, so only
Star tracks above their min shrink; otherwise the Grid overflows.

## Grid inter-track spacing

`Grid.row_spacing` and `Grid.column_spacing` describe gaps between adjacent tracks, not edge padding.
For an axis with N tracks, Measure and Arrange reserve `(N - 1) * spacing` from the available
track area. Desired size includes that gap total; arranged child origins include the gaps preceding
their tracks. Resolved track-size queries report only track extents, so callers that resize or
constrain tracks do not accidentally include spacing in pane sizes. Spacing values are normalized
to zero when negative or non-finite. The default is zero, preserving existing Grid layouts.

## Invalidation

Property changes declare whether they affect measure, arrange, or paint. `RelayoutHost` coalesces repeated requests and runs a new root pass; elements do not synchronously recurse into layout from a setter. The root pass reuses every result that is still valid; see "Layout result reuse".

Inactive subtrees do not schedule independent layout. Reactivation invalidates from their host boundary.

## Layout result reuse

Each `UIElement` owns a `LayoutCacheState` (`crates/elwindui-core/src/ui/layout_cache.rs`) that
follows WinUI's per-element layout flags:

- `measure_valid` / `arrange_valid`, plus the last `available`, desired size, and `final_rect`.
- `measure_dirty_path` / `arrange_dirty_path`: some Visual descendant is invalid.
- A generation stamp combining `text_backend_generation()` with a bump from
  `invalidate_all_layout_caches()`, so a backend-wide metric change makes every result stale
  without walking a tree.

`measure(available)` returns immediately when the element is valid, the generation is current,
and `available` is bit-identical to the last call (WinUI `MeasureInternal`'s same-constraint
bypass). A valid element on a measure dirty path re-measures only its dirty children, each with
that child's own previous constraint. As in WinUI `CUIElement::Measure` / `Arrange`, the path
flag is cleared before the children are walked, and the walk repeats while an invalidation raised
during it (for example a child's override invalidating an earlier sibling) has set the flag
again, so that invalidation is not lost. It runs its own `measure_override` only when a dirty child
was never measured or reports a different DesiredSize (WinUI `OnChildDesiredSizeChanged` →
`InvalidateMeasure`). A full Measure always invalidates the element's arrangement. `arrange`
mirrors this with the previous `final_rect` and the arrange dirty path. As in WinUI
`ArrangeInternal`, a pending Measure runs before Arrange, with the element's previous constraint
(the final size if it was never measured). A pending Measure means a missing or invalid
measurement, or a measure dirty path below. When that Measure changes a previously consumed
DesiredSize, the parent's Measure becomes invalid. With reuse disabled, Arrange measures only an
element whose measurement is missing, and with its final size, as the pre-#288 full pass did.

`layout_root` repeats the measure and arrange pass while the root still has pending work, up to
eight passes, like WinUI's `UpdateLayout`. The work it repeats for is an invalidation raised
during the pass, such as a DesiredSize change found by a Measure during Arrange. With reuse
disabled it runs the single full pass.

Invalidation:

- `invalidate_measure` marks the element measure- and arrange-invalid, and every Visual ancestor
  on both dirty paths.
- Setting an attached property (`set_attached`, and `set_attached_if_changed` when the value
  changes) invalidates the element's Measure and its Visual parent's Measure. The parent owns and
  reads the value (`Grid` places children by `Grid::row` / `Grid::column`), as WinUI
  `CFrameworkElement::OnPropertyChanged` invalidates the parent Grid when `Grid.Row` /
  `Grid.Column` changes. `invalidate_arrange` does the same for arrange only. `invalidate()`
  is arrange-only, like WPF's `InvalidateVisual`; a measure-affecting change calls
  `invalidate_measure` (audited in #288). Ancestors receive flags only; their observable `measured_size` /
  `arranged_*` stay intact.
- Inputs inherited through the Visual tree mark the whole subtree stale: a non-`Foreground`
  text-style change, `set_environment_context`, and attaching to a new Visual parent. Starting an
  exit transition marks the element measure-invalid without clearing its retained arrangement.
- A native measurement that becomes available only after a backend readiness event must
  invalidate the owning element when that event fires. The WinUI 3 Loaded barrier invalidates
  every loaded native owner, whose pre-Loaded measurement was zero, not only the root. On AppKit
  a control's `fittingSize` is rounded for the window's backing scale only once the control's own
  `layout` has run in that window, and a content change makes it provisional again. Before and
  after each pass `TreeHost` therefore lays out the native controls measured since their last
  check and invalidates each owner whose size changed. A change found after the pass runs another
  one before anything is drawn, whose measurements are checked the same way, so an update ends with
  every measurement checked and the next unchanged pass reads no native size. A size that still
  changes after a fixed number of passes is reported once, and its owner stays measure-invalid for
  the next update; requests that other elements deferred meanwhile still get their own follow-up
  update. The check is remembered per backing scale, so a control is checked again after a scale
  change, or once its page is shown again if it was hidden then. Outside a window AppKit returns to
  the provisional size. A host therefore pairs that reading with the settled size at the moment its
  controls leave the window, only for controls whose content Core has measured, and Measure reports
  the settled size for it: a page measured before it is back in the window agrees with a full pass.
- While an element measures itself (template application and `measure_override`), an
  invalidation of that element is ignored, and dirty-path propagation stops at it (WinUI
  `GetIsMeasuringSelf`): the Measure in progress produces the current result. A dirty-path flag with no dirty child
  is stale (a descendant was invalidated and then measured later in the same pass) and is
  cleared. Every Visual-parent edge comes from the Visual collection, so the shortcut walks that
  collection, not the overridable `visual_children()`.

As in WinUI, a parent's Measure depends only on its children's DesiredSize. An override never
reads a grandchild's geometry. For example, a `CustomTabViewItem` reports its natural header width
as its own DesiredSize, and `CustomGridSplitter` reports its template Grid's DesiredSize.

Diagnostics: `ELWINDUI_LAYOUT_CACHE=off` restores the full pass. `ELWINDUI_LAYOUT_CACHE=verify`
re-runs a full pass after every `layout_root` and panics if any geometry differs. Under
`ELWINDUI_PERF_TRACE`, each `layout_root` reports how many overrides it ran.

## Host boundary

Every root or independently hosted subtree has one layout host that owns the current viewport, pending invalidation, and backend application of final rectangles. Container implementations such as `TabView` delegate page layout to those boundaries instead of mixing two root coordinate systems.

A host consumes a viewport supplied by its owner. Native size changes produced by that same host's own layout/presentation must never feed back as a viewport invalidation to itself. Nested hosts receive viewport changes only from their parent/native-container authority (e.g. a window, a tab strip, a scroll viewport, a popup placement) — never from observing their own native output. A backend that lets a host's own presentation size double as its next layout input creates a same-host feedback cascade: each layout's own size output re-triggers another layout of the same host, one step per event-loop turn, with no natural termination.
