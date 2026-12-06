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

## Grid inter-track spacing

Grid probes natural child sizes only when an axis contains an Auto or implicit track, or a Star
track with an unconstrained viewport. If both axes consist entirely of Fixed tracks and finite
Star tracks, the existing constrained track resolver can determine every cell without child
metrics. That path measures each child once at its resolved cell size. It preserves the same
spacing, min/max constraints, DesiredSize, and Arrange resolution while avoiding multiplicative
natural-size probes through nested fully determined Grids. It is independent of the generic
layout result reuse below.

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
and `available` is bit-identical to the last call. A valid element on a measure dirty path
re-measures only its dirty children, each with that child's own last `available`. If every
re-measured child reports its previous desired size, the element stays valid. Otherwise it runs
its full `measure_override`. It also runs the full override when a dirty child was never
measured, or when the child was measured with several distinct sizes in its last measuring pass
(for example, a Grid probing a natural size and then a cell size). The parent's earlier
decisions may depend on a probe result that a single re-measure cannot reproduce. `arrange`
mirrors this with `final_rect` and the arrange dirty path. A full Measure always invalidates the
element's arrangement.

Invalidation:

- `invalidate_measure` marks the element measure- and arrange-invalid, and every Visual ancestor
  on both dirty paths. `invalidate_arrange` does the same for arrange only. `invalidate()`
  is arrange-only, like WPF's `InvalidateVisual`; a measure-affecting change calls
  `invalidate_measure` (audited in #288). Ancestors receive flags only; their observable `measured_size` /
  `arranged_*` stay intact.
- Inputs inherited through the Visual tree mark the whole subtree stale: a non-`Foreground`
  text-style change, `set_environment_context`, and attaching to a new Visual parent. Starting an
  exit transition marks the element measure-invalid without clearing its retained arrangement.
- A native measurement that becomes available only after a backend readiness event must
  invalidate the owning element when that event fires. The WinUI 3 Loaded barrier invalidates
  every loaded native owner, whose pre-Loaded measurement was zero, not only the root.
- Validity is set at the start of a full recompute, so an invalidation raised from inside an
  override leaves the element invalid for the next pass. A dirty-path flag with no dirty child
  is stale (a descendant was invalidated and then measured later in the same pass) and is
  cleared. Every Visual-parent edge comes from the Visual collection, so the shortcut walks that
  collection, not the overridable `visual_children()`.

An element whose `measure_override` reads geometry deeper than its direct children's desired
sizes overrides the hidden `__measure_reads_descendant_geometry()` to return `true`. It then
never takes the measure dirty-path shortcut (`CustomTabStripPresenter`, `CustomGridSplitter`).

Diagnostics: `ELWINDUI_LAYOUT_CACHE=off` restores the full pass. `ELWINDUI_LAYOUT_CACHE=verify`
re-runs a full pass after every `layout_root` and panics if any geometry differs. Under
`ELWINDUI_PERF_TRACE`, each `layout_root` reports how many overrides it ran.

## Host boundary

Every root or independently hosted subtree has one layout host that owns the current viewport, pending invalidation, and backend application of final rectangles. Container implementations such as `TabView` delegate page layout to those boundaries instead of mixing two root coordinate systems.

A host consumes a viewport supplied by its owner. Native size changes produced by that same host's own layout/presentation must never feed back as a viewport invalidation to itself. Nested hosts receive viewport changes only from their parent/native-container authority (e.g. a window, a tab strip, a scroll viewport, a popup placement) — never from observing their own native output. A backend that lets a host's own presentation size double as its next layout input creates a same-host feedback cascade: each layout's own size output re-triggers another layout of the same host, one step per event-loop turn, with no natural termination.

For a Grid whose columns resolve independently of child metrics (Fixed or finite Star),
the natural-size pass uses those resolved column widths even when Auto rows still require
child heights. This lets width-dependent content such as wrapped text determine the Auto row
height in the existing two passes; it does not add a third recursive measurement pass.

When Auto columns prevent resolving columns up front, the Grid follows WinUI's order: the
natural-size pass resolves Auto/Fixed column widths, finite Star columns then take the remaining
width, and only the children in Star columns are measured again at that resolved width before row
sizes are resolved. Wrapped content beside Auto columns (for example a title next to collapsible
action buttons) therefore contributes its wrapped height to an Auto row, and a collapsed child in
an Auto column takes no width.
