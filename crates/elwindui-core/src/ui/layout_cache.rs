//! WinUI-style layout result reuse (Issue #288, `docs/design/runtime/layout_design.md` "Layout
//! result reuse").
//!
//! Every [`UIElement`] carries a [`LayoutCacheState`]: whether its last Measure / Arrange result is
//! still valid, the inputs that produced it, and whether some Visual descendant was invalidated
//! (the measure / arrange *dirty path*). `UIElementExt::measure` / `arrange` consult this state to
//! return early for clean subtrees and to walk only dirty paths, so a relayout costs the
//! invalidated paths rather than the whole tree.
//!
//! The observable contract of `measured_size()` / `arranged_*()` is unchanged: only the element
//! that is itself invalidated loses its cached geometry. Ancestors receive dirty-path flags only.

use super::*;

thread_local! {
    /// Bumped by [`invalidate_all_layout_caches`]. Combined with the text-backend generation into
    /// the generation every cached result is stamped with.
    static LAYOUT_GENERATION_BUMP: Cell<u64> = const { Cell::new(0) };
    /// `None` until first read; then the `ELWINDUI_LAYOUT_CACHE` diagnostic switch (or a test
    /// override).
    static LAYOUT_CACHE_ENABLED: Cell<Option<bool>> = const { Cell::new(None) };
    /// `None` until first read; then whether `ELWINDUI_LAYOUT_CACHE=verify` is set (or a test
    /// override).
    static LAYOUT_CACHE_VERIFY: Cell<Option<bool>> = const { Cell::new(None) };
    /// `measure_override` / `arrange_override` invocations since the last `layout_root` began.
    static OVERRIDE_COUNTS: Cell<LayoutOverrideCounts> = const {
        Cell::new(LayoutOverrideCounts {
            measure: 0,
            arrange: 0,
        })
    };
}

/// How many `measure_override` / `arrange_override` calls a layout pass executed. Reported under
/// `ELWINDUI_PERF_TRACE` and read by tests that prove clean subtrees are skipped.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LayoutOverrideCounts {
    pub measure: u64,
    pub arrange: u64,
}

/// The override counters accumulated since the most recent `layout_root` started.
#[doc(hidden)]
pub fn layout_override_counts() -> LayoutOverrideCounts {
    OVERRIDE_COUNTS.with(Cell::get)
}

/// Makes every cached Measure / Arrange result stale without walking any tree. A backend calls this
/// when an input shared by every element changes outside the element property system (for
/// example a font or text-metrics change). Text-backend registration already does this
/// implicitly through `text_backend_generation`.
#[doc(hidden)]
pub fn invalidate_all_layout_caches() {
    LAYOUT_GENERATION_BUMP.with(|bump| bump.set(bump.get().wrapping_add(1)));
}

/// Whether reuse is active. `ELWINDUI_LAYOUT_CACHE=off` (also `0` / `false`) restores the
/// pre-#288 full pass for regression bisecting.
pub(crate) fn layout_cache_enabled() -> bool {
    LAYOUT_CACHE_ENABLED.with(|enabled| {
        if let Some(value) = enabled.get() {
            return value;
        }
        let value = !matches!(
            std::env::var("ELWINDUI_LAYOUT_CACHE").as_deref(),
            Ok("off" | "0" | "false")
        );
        enabled.set(Some(value));
        value
    })
}

/// `ELWINDUI_LAYOUT_CACHE=verify`: after every incremental `layout_root`, re-run a full pass with
/// reuse disabled and panic if any element's geometry differs. A diagnostic for auditing missing
/// invalidations (#288); never enabled by default.
pub(crate) fn layout_cache_verify() -> bool {
    LAYOUT_CACHE_VERIFY.with(|verify| {
        if let Some(value) = verify.get() {
            return value;
        }
        let value = matches!(
            std::env::var("ELWINDUI_LAYOUT_CACHE").as_deref(),
            Ok("verify")
        );
        verify.set(Some(value));
        value
    }) && layout_cache_enabled()
}

type GeometrySnapshot = Vec<(
    u64,
    &'static str,
    Option<Size>,
    Option<f32>,
    Option<f32>,
    Option<Point>,
)>;

fn snapshot_geometry(root: &Rc<dyn UIElementExt>) -> GeometrySnapshot {
    fn walk(element: &Rc<dyn UIElementExt>, out: &mut GeometrySnapshot) {
        out.push((
            element.render_group_id(),
            element.type_name(),
            element.measured_size(),
            element.arranged_width(),
            element.arranged_height(),
            element.arranged_offset(),
        ));
        for child in element.as_ui_element().visual_collection.to_vec() {
            walk(&child, out);
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

/// Implements `ELWINDUI_LAYOUT_CACHE=verify` for one `layout_root` that has just run `pass`.
pub(crate) fn verify_against_full_pass(root: &Rc<dyn UIElementExt>, pass: impl Fn()) {
    let incremental = snapshot_geometry(root);
    LAYOUT_CACHE_ENABLED.with(|enabled| enabled.set(Some(false)));
    pass();
    LAYOUT_CACHE_ENABLED.with(|enabled| enabled.set(Some(true)));
    let full = snapshot_geometry(root);
    if incremental != full {
        let mismatches: Vec<String> = incremental
            .iter()
            .zip(full.iter())
            .filter(|(left, right)| left != right)
            .take(8)
            .map(|(left, right)| {
                format!(
                    "incremental {left:?}
       full {right:?}"
                )
            })
            .collect();
        panic!(
            "ELWINDUI_LAYOUT_CACHE=verify: incremental layout differs from a full pass              ({} vs {} elements)
{}",
            incremental.len(),
            full.len(),
            mismatches.join("
")
        );
    }
}

/// Test-only override of the `ELWINDUI_LAYOUT_CACHE` switch for the current thread.
#[cfg(test)]
pub(crate) fn set_layout_cache_enabled_for_test(enabled: bool) {
    LAYOUT_CACHE_ENABLED.with(|cell| cell.set(Some(enabled)));
}

/// Test-only override of `ELWINDUI_LAYOUT_CACHE=verify` for the current thread; tests that count
/// override calls disable the extra verification pass.
#[cfg(test)]
pub(crate) fn set_layout_cache_verify_for_test(verify: bool) {
    LAYOUT_CACHE_VERIFY.with(|cell| cell.set(Some(verify)));
}

fn current_generation() -> (u64, u64) {
    (
        crate::graphics::text_backend_generation(),
        LAYOUT_GENERATION_BUMP.with(Cell::get),
    )
}

/// Starts a new layout pass: resets the override counters.
pub(crate) fn begin_layout_pass() {
    OVERRIDE_COUNTS.with(|counts| counts.set(LayoutOverrideCounts::default()));
}

pub(crate) fn count_measure_override() {
    OVERRIDE_COUNTS.with(|counts| {
        let mut value = counts.get();
        value.measure += 1;
        counts.set(value);
    });
}

pub(crate) fn count_arrange_override() {
    OVERRIDE_COUNTS.with(|counts| {
        let mut value = counts.get();
        value.arrange += 1;
        counts.set(value);
    });
}

/// Per-element layout validity. See the module documentation.
#[derive(Default)]
pub(crate) struct LayoutCacheState {
    measure_valid: Cell<bool>,
    arrange_valid: Cell<bool>,
    measure_dirty_path: Cell<bool>,
    arrange_dirty_path: Cell<bool>,
    /// The available size of this element's latest Measure call.
    last_available: Cell<Option<Size>>,
    /// The desired size produced by the latest Measure call. Unlike `measured_size`, an
    /// invalidation does not clear it, so a parent can compare a re-measure against it.
    last_desired: Cell<Option<Size>>,
    /// The final rect of the latest full Arrange.
    last_final_rect: Cell<Option<Rect>>,
    generation: Cell<(u64, u64)>,
    /// Set while this element runs its own full Measure (WinUI `GetIsMeasuringSelf`). An
    /// invalidation of the element during that time is ignored: the Measure in progress produces
    /// the up-to-date result.
    measuring_self: Cell<bool>,
    /// Set while Arrange runs this element's pending Measure (WinUI `GetIsMeasureDuringArrange`),
    /// which does not notify the parent of a DesiredSize change from Measure itself.
    measuring_during_arrange: Cell<bool>,
}

impl std::fmt::Debug for LayoutCacheState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LayoutCacheState")
            .field("measure_valid", &self.measure_valid.get())
            .field("arrange_valid", &self.arrange_valid.get())
            .field("measure_dirty_path", &self.measure_dirty_path.get())
            .field("arrange_dirty_path", &self.arrange_dirty_path.get())
            .finish()
    }
}

/// What `measure` may do for a given call.
pub(crate) enum MeasureReuse {
    /// The cached result is valid and nothing below is dirty.
    Clean,
    /// The cached result is valid but some descendant is dirty.
    DirtyPath,
    /// `measure_override` must run.
    Full,
}

impl LayoutCacheState {
    fn is_current(&self) -> bool {
        self.generation.get() == current_generation()
    }

    pub(crate) fn measure_reuse(&self, available: Size, measured: Option<Size>) -> MeasureReuse {
        if !layout_cache_enabled()
            || !self.measure_valid.get()
            || measured.is_none()
            || self.last_available.get() != Some(available)
            || !self.is_current()
        {
            MeasureReuse::Full
        } else if self.measure_dirty_path.get() {
            MeasureReuse::DirtyPath
        } else {
            MeasureReuse::Clean
        }
    }

    /// Called at the start of a full Measure. Validity is set *before* the override runs so an
    /// invalidation raised from inside it leaves the element invalid for the next pass.
    pub(crate) fn begin_full_measure(&self) {
        self.measure_valid.set(true);
        self.measure_dirty_path.set(false);
        // A re-measured element must be re-arranged even if its final rect is unchanged.
        self.arrange_valid.set(false);
    }

    pub(crate) fn set_measuring_self(&self, measuring: bool) {
        self.measuring_self.set(measuring);
    }

    pub(crate) fn set_measuring_during_arrange(&self, measuring: bool) {
        self.measuring_during_arrange.set(measuring);
    }

    /// The desired size of the latest Measure, kept across invalidations.
    pub(crate) fn last_desired(&self) -> Option<Size> {
        self.last_desired.get()
    }

    /// Whether this element or a descendant still needs Measure or Arrange.
    pub(crate) fn needs_layout(&self) -> bool {
        self.needs_measure() || self.needs_arrange()
    }

    pub(crate) fn finish_measure(&self, available: Size, desired: Size) {
        self.last_available.set(Some(available));
        self.last_desired.set(Some(desired));
        self.generation.set(current_generation());
    }

    pub(crate) fn arrange_reusable(&self, final_rect: Rect, arranged: bool) -> Option<bool> {
        if !layout_cache_enabled()
            || !self.arrange_valid.get()
            || !arranged
            || self.last_final_rect.get() != Some(final_rect)
            || !self.is_current()
        {
            return None;
        }
        Some(self.arrange_dirty_path.get())
    }

    pub(crate) fn begin_full_arrange(&self, final_rect: Rect) {
        self.arrange_valid.set(true);
        self.arrange_dirty_path.set(false);
        self.last_final_rect.set(Some(final_rect));
    }

    /// A non-participating Arrange leaves no reusable arrangement behind.
    pub(crate) fn forget_arrangement(&self) {
        self.arrange_valid.set(false);
        self.last_final_rect.set(None);
    }

    fn needs_measure(&self) -> bool {
        !self.measure_valid.get() || self.measure_dirty_path.get() || !self.is_current()
    }

    fn needs_arrange(&self) -> bool {
        !self.arrange_valid.get() || self.arrange_dirty_path.get() || !self.is_current()
    }
}

/// The constraint `arrange` must measure with first, or `None` when Measure is not pending. Measure
/// is pending when the element has no measurement, its measurement is invalid, or a descendant is
/// on its measure dirty path. As in WinUI `ArrangeInternal`, the previous constraint is reused and
/// `final_size` is the fallback for a never-measured element. With reuse disabled the pre-#288
/// full pass is restored exactly: only a missing measurement counts, and it is measured with
/// `final_size`.
pub(crate) fn pending_measure_constraint(base: &UIElement, final_size: Size) -> Option<Size> {
    if !layout_cache_enabled() {
        return base.measured_size.get().is_none().then_some(final_size);
    }
    let cache = &base.layout_cache;
    let pending = base.measured_size.get().is_none() || cache.needs_measure();
    pending.then(|| cache.last_available.get().unwrap_or(final_size))
}

/// After a Measure that ran during Arrange: when the element's DesiredSize changed, its parent's
/// Measure becomes invalid (flags only, as WinUI `OnChildDesiredSizeChanged`), so the next
/// iteration of `layout_root` re-measures the parent.
pub(crate) fn note_measure_during_arrange(base: &UIElement, previous: Option<Size>) {
    // A never-measured element's DesiredSize was not consumed by its parent, so its first
    // measurement changes nothing the parent decided.
    if !layout_cache_enabled() || previous.is_none() || base.measured_size.get() == previous {
        return;
    }
    if let Some(parent) = base.visual_parent.borrow().as_ref().and_then(Weak::upgrade) {
        mark_measure_invalid(parent.as_ui_element());
    }
}

/// After a full Measure that is not Arrange's pending Measure: when the DesiredSize changed, the
/// parent's Measure becomes invalid, as WinUI `CUIElement::MeasureInternal` calls the parent's
/// `OnChildDesiredSizeChanged` (an `InvalidateMeasure`). A parent measuring itself ignores it
/// (`GetIsMeasuringSelf`): it is the caller and consumes the new DesiredSize now. This covers a
/// child measured on its own (outside its parent's Measure), which the parent's dirty-path walk
/// would otherwise skip as already valid. A never-measured element has no consumed DesiredSize.
pub(crate) fn notify_parent_of_desired_change(base: &UIElement, previous: Option<Size>) {
    if !layout_cache_enabled()
        || base.layout_cache.measuring_during_arrange.get()
        || previous.is_none()
        || base.measured_size.get() == previous
    {
        return;
    }
    if let Some(parent) = base.visual_parent.borrow().as_ref().and_then(Weak::upgrade) {
        mark_measure_invalid(parent.as_ui_element());
    }
}

/// WinUI `CLayoutManager::MaxLayoutIterations`-style cap for `layout_root`'s repeat loop.
pub(crate) const MAX_LAYOUT_ITERATIONS: usize = 8;

/// `invalidate_measure`'s cache half: this element must re-measure and re-arrange, and every Visual
/// ancestor lies on both dirty paths.
pub(crate) fn mark_measure_invalid(base: &UIElement) {
    if base.layout_cache.measuring_self.get() {
        return;
    }
    base.layout_cache.measure_valid.set(false);
    base.layout_cache.arrange_valid.set(false);
    mark_ancestor_paths(base, true);
}

/// Applies the cache half of an invalidation of `kind` without touching observable geometry, for
/// producers that change a layout input outside `invalidate_*` (for example an animation frame
/// that writes a presentation value and then calls `request_relayout`).
pub(crate) fn mark_invalid_for_kind(base: &UIElement, kind: InvalidationKind) {
    match kind {
        InvalidationKind::Measure => mark_measure_invalid(base),
        InvalidationKind::Arrange => mark_arrange_invalid(base),
        InvalidationKind::Render => {}
    }
}

/// `invalidate_arrange`'s cache half: this element must re-arrange, and every Visual ancestor lies
/// on the arrange dirty path.
pub(crate) fn mark_arrange_invalid(base: &UIElement) {
    base.layout_cache.arrange_valid.set(false);
    mark_ancestor_paths(base, false);
}

/// Invalidates the cached results of `root` and its whole Visual subtree (inputs inherited from
/// an ancestor, or a new Visual parent), and puts every ancestor on both dirty paths. Leaves the
/// observable `measured_size` / `arranged_*` geometry untouched and requests no relayout; callers
/// pair it with the `invalidate_*` call that schedules the pass.
pub(crate) fn mark_subtree_stale(root: &UIElement) {
    fn walk(base: &UIElement) {
        base.layout_cache.measure_valid.set(false);
        base.layout_cache.arrange_valid.set(false);
        for child in base.visual_collection.to_vec() {
            walk(child.as_ui_element());
        }
    }
    walk(root);
    mark_ancestor_paths(root, true);
}

/// Walks the Visual ancestors without stopping at an already-set flag: a flag that is already set
/// says nothing reliable about its own ancestors when an invalidation arrives during a pass. The
/// walk stops at an ancestor that is measuring itself.
fn mark_ancestor_paths(base: &UIElement, measure: bool) {
    let mut current = base.visual_parent.borrow().as_ref().and_then(Weak::upgrade);
    while let Some(element) = current {
        let cache = &element.as_ui_element().layout_cache;
        if cache.measuring_self.get() {
            // An ancestor measuring itself (and every ancestor above it, which is measuring
            // too) produces its result now; a child it still needs is measured by that Measure,
            // and one it leaves unmeasured is measured before Arrange.
            break;
        }
        if measure {
            cache.measure_dirty_path.set(true);
        }
        cache.arrange_dirty_path.set(true);
        current = element.visual_parent();
    }
}

/// The dirty-path Measure shortcut for a valid element (WinUI `CUIElement::Measure` on the measure
/// dirty path). Returns `false` when the element must instead run its full `measure_override`.
///
/// As in WinUI, the path flag is cleared *before* the children are walked, and the walk repeats
/// while an invalidation raised during it (for example a child's override invalidating an earlier
/// sibling) has set the flag again. Clearing it afterwards would discard that invalidation. If the
/// element itself became measure-invalid during the walk, its full Measure runs instead. After
/// `MAX_LAYOUT_ITERATIONS` walks the flag is left set, so `layout_root` runs another pass.
pub(crate) fn remeasure_dirty_path(base: &UIElement) -> bool {
    let cache = &base.layout_cache;
    for _ in 0..MAX_LAYOUT_ITERATIONS {
        cache.measure_dirty_path.set(false);
        if !remeasure_dirty_children(base) || !cache.measure_valid.get() {
            return false;
        }
        if !cache.measure_dirty_path.get() {
            return true;
        }
    }
    true
}

/// The Arrange counterpart of [`remeasure_dirty_path`] (WinUI `CUIElement::Arrange` on the arrange
/// dirty path): the flag is cleared before the walk and the walk repeats while it is set again.
/// Returns `false` when the element must run its full Arrange instead.
pub(crate) fn rearrange_dirty_path(base: &UIElement) -> bool {
    let cache = &base.layout_cache;
    for _ in 0..MAX_LAYOUT_ITERATIONS {
        cache.arrange_dirty_path.set(false);
        if !rearrange_dirty_children(base) || !cache.arrange_valid.get() {
            return false;
        }
        if !cache.arrange_dirty_path.get() {
            return true;
        }
    }
    true
}

/// One walk of [`remeasure_dirty_path`]: re-measures only dirty children, each with its own
/// previous constraint. Returns `false` when the element must instead run its full
/// `measure_override`, which in WinUI is the `OnChildDesiredSizeChanged` → `InvalidateMeasure`
/// path: a dirty child was never measured or now reports a different desired size.
fn remeasure_dirty_children(base: &UIElement) -> bool {
    for child in base.visual_collection.to_vec() {
        let cache = &child.as_ui_element().layout_cache;
        if !cache.needs_measure() && child.measured_size().is_some() {
            continue;
        }
        let (Some(available), Some(previous)) =
            (cache.last_available.get(), cache.last_desired.get())
        else {
            return false;
        };
        child.measure(available);
        if child.measured_size() != Some(previous) {
            return false;
        }
    }
    // A path flag with no dirty child is stale: a descendant was invalidated during the previous
    // pass and then measured later in that same pass. Every Visual-parent edge is created by the
    // Visual collection (`UIElementVisualCollection::add`/`insert`), so no dirty descendant can
    // hide outside it.
    true
}

/// One walk of [`rearrange_dirty_path`]: re-arranges only dirty children with their own last final
/// rect. Returns `false` when a dirty child was never arranged.
fn rearrange_dirty_children(base: &UIElement) -> bool {
    for child in base.visual_collection.to_vec() {
        let cache = &child.as_ui_element().layout_cache;
        if !cache.needs_arrange() && child.arranged_offset().is_some() {
            continue;
        }
        if !child.participates_in_layout() {
            // Becoming non-participating is a measure change, so the parent's measure would have
            // escalated; re-running the child's own early-return path is still correct.
            child.arrange(Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            });
            continue;
        }
        let Some(final_rect) = cache.last_final_rect.get() else {
            return false;
        };
        child.arrange(final_rect);
    }
    // See `remeasure_dirty_children` on stale path flags.
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testsupport::{HeightDependentProbe, LayoutHookProbe, MeasureProbe, size};

    fn probe(width: f32, height: f32) -> Rc<MeasureProbe> {
        MeasureProbe::new(size(width, height))
    }

    fn calls(probe: &MeasureProbe) -> usize {
        probe.calls.borrow().len()
    }

    fn vertical(children: &[Rc<MeasureProbe>]) -> Rc<VerticalLayout> {
        let layout = VerticalLayout::new();
        for child in children {
            layout.children().add(child.clone());
        }
        layout
    }

    fn layout(root: &Rc<dyn UIElementExt>, available: Size) -> LayoutOverrideCounts {
        // These tests count override calls, which the verification pass would double.
        set_layout_cache_verify_for_test(false);
        crate::ui::layout_root(root, available);
        layout_override_counts()
    }

    fn geometry(
        element: &dyn UIElementExt,
    ) -> (Option<Size>, Option<f32>, Option<f32>, Option<Point>) {
        (
            element.measured_size(),
            element.arranged_width(),
            element.arranged_height(),
            element.arranged_offset(),
        )
    }

    /// Builds the same three-probe tree, applies `mutate`, and lays it out with reuse on (after a
    /// warm pass) and with a fresh tree and reuse off, returning both probes' geometries.
    fn assert_matches_full_pass(mutate: impl Fn(&[Rc<MeasureProbe>])) {
        let build = || {
            let probes = vec![probe(10.0, 10.0), probe(20.0, 20.0), probe(30.0, 30.0)];
            let root: Rc<dyn UIElementExt> = vertical(&probes);
            (root, probes)
        };
        let available = size(200.0, 200.0);
        let (incremental_root, incremental) = build();
        layout(&incremental_root, available);
        mutate(&incremental);
        layout(&incremental_root, available);

        let (full_root, full) = build();
        mutate(&full);
        set_layout_cache_enabled_for_test(false);
        layout(&full_root, available);
        set_layout_cache_enabled_for_test(true);

        assert_eq!(
            geometry(incremental_root.as_ref()),
            geometry(full_root.as_ref())
        );
        for (left, right) in incremental.iter().zip(&full) {
            assert_eq!(geometry(left.as_ref()), geometry(right.as_ref()));
        }
    }

    #[test]
    fn a_clean_tree_runs_no_overrides_on_the_next_pass() {
        let probes = [probe(10.0, 10.0), probe(20.0, 20.0)];
        let root: Rc<dyn UIElementExt> = vertical(&probes);
        let first = layout(&root, size(100.0, 100.0));
        assert_eq!(first.measure, 3);
        assert_eq!(first.arrange, 3);
        assert_eq!(
            layout(&root, size(100.0, 100.0)),
            LayoutOverrideCounts::default()
        );
        assert_eq!(calls(&probes[0]), 1);
    }

    #[test]
    fn an_invalidated_leaf_with_an_unchanged_desired_size_reruns_only_itself() {
        let probes = [probe(10.0, 10.0), probe(20.0, 20.0), probe(30.0, 30.0)];
        let root: Rc<dyn UIElementExt> = vertical(&probes);
        layout(&root, size(100.0, 100.0));
        let before = geometry(probes[1].as_ref());

        probes[1].invalidate_measure();
        let counts = layout(&root, size(100.0, 100.0));
        assert_eq!(
            counts,
            LayoutOverrideCounts {
                measure: 1,
                arrange: 1
            }
        );
        assert_eq!(calls(&probes[0]), 1);
        assert_eq!(calls(&probes[1]), 2);
        assert_eq!(calls(&probes[2]), 1);
        assert_eq!(geometry(probes[1].as_ref()), before);
    }

    #[test]
    fn a_changed_desired_size_escalates_to_the_parent_override() {
        let probes = [probe(10.0, 10.0), probe(20.0, 20.0), probe(30.0, 30.0)];
        let layout_node = vertical(&probes);
        let root: Rc<dyn UIElementExt> = layout_node.clone();
        layout(&root, size(100.0, 100.0));

        probes[0].set_height(15.0);
        let counts = layout(&root, size(100.0, 100.0));
        assert_eq!(counts.measure, 2, "the probe and its parent");
        assert_eq!(calls(&probes[1]), 1, "clean siblings keep their measure");
        assert_eq!(probes[1].arranged_offset(), Some(Point { x: 0.0, y: 15.0 }));
        assert_eq!(layout_node.measured_size(), Some(size(30.0, 65.0)));
    }

    #[test]
    fn a_changed_available_size_recomputes() {
        let probes = [probe(10.0, 10.0)];
        let root: Rc<dyn UIElementExt> = vertical(&probes);
        layout(&root, size(100.0, 100.0));
        let counts = layout(&root, size(120.0, 100.0));
        assert_eq!(counts.measure, 2);
        assert_eq!(probes[0].last_available().width, 120.0);
    }

    #[test]
    fn arrange_invalidation_skips_measure_and_rearranges_only_the_dirty_path() {
        let probes = [probe(10.0, 10.0), probe(20.0, 20.0)];
        let root: Rc<dyn UIElementExt> = vertical(&probes);
        layout(&root, size(100.0, 100.0));

        probes[1].set_horizontal_alignment(HorizontalAlignment::Right);
        let counts = layout(&root, size(100.0, 100.0));
        assert_eq!(
            counts,
            LayoutOverrideCounts {
                measure: 0,
                arrange: 1
            }
        );
        assert_eq!(
            probes[1].arranged_offset(),
            Some(Point { x: 80.0, y: 10.0 })
        );
    }

    #[test]
    fn a_grid_reruns_only_when_a_dirty_childs_desired_size_changes() {
        // WinUI: a dirty child is re-measured with its own previous constraint, and its parent's
        // override runs only if the child's DesiredSize changed (`OnChildDesiredSizeChanged`).
        let grid = Grid::new();
        grid.set_columns(vec![GridLength::Auto, GridLength::Star(1.0)]);
        let auto = probe(10.0, 10.0);
        let star = probe(10.0, 10.0);
        auto.set_attached_if_changed("Grid", "column", 0i32);
        star.set_attached_if_changed("Grid", "column", 1i32);
        grid.children().add(auto.clone());
        grid.children().add(star.clone());
        let root: Rc<dyn UIElementExt> = grid.clone();
        layout(&root, size(100.0, 100.0));

        star.invalidate_measure();
        let counts = layout(&root, size(100.0, 100.0));
        assert_eq!(counts.measure, 1, "only the star child: {counts:?}");
        assert_eq!(calls(&auto), 1);

        star.set_width(30.0);
        let counts = layout(&root, size(100.0, 100.0));
        assert_eq!(counts.measure, 2, "the star child and the Grid: {counts:?}");
        assert_eq!(grid.measured_size(), Some(size(40.0, 10.0)));
    }

    #[test]
    fn reparenting_remeasures_the_moved_subtree() {
        let moved = probe(10.0, 10.0);
        let first = vertical(std::slice::from_ref(&moved));
        let second = vertical(&[]);
        let root_node = vertical(&[]);
        root_node.children().add(first.clone());
        root_node.children().add(second.clone());
        let root: Rc<dyn UIElementExt> = root_node;
        layout(&root, size(100.0, 100.0));
        assert_eq!(calls(&moved), 1);

        let moved_node: Rc<dyn UIElementExt> = moved.clone();
        assert!(first.children().remove(&moved_node));
        second.children().add(moved.clone());
        layout(&root, size(100.0, 100.0));
        assert_eq!(calls(&moved), 2);
    }

    #[test]
    fn an_inherited_text_style_change_remeasures_descendants() {
        let leaf = probe(10.0, 10.0);
        let control = Control::new();
        control.set_visual_root(vertical(std::slice::from_ref(&leaf)));
        let root: Rc<dyn UIElementExt> = control.clone();
        layout(&root, size(100.0, 100.0));
        assert_eq!(calls(&leaf), 1);

        control.set_font_size(20.0);
        layout(&root, size(100.0, 100.0));
        assert_eq!(calls(&leaf), 2);
    }

    #[test]
    fn an_environment_change_remeasures_the_subtree() {
        let leaf = probe(10.0, 10.0);
        let container = vertical(std::slice::from_ref(&leaf));
        let root_node = vertical(&[]);
        root_node.children().add(container.clone());
        let root: Rc<dyn UIElementExt> = root_node;
        layout(&root, size(100.0, 100.0));
        assert_eq!(calls(&leaf), 1);

        container.set_environment_context(crate::environment::EnvironmentContext::root().derive());
        layout(&root, size(100.0, 100.0));
        assert_eq!(calls(&leaf), 2);
    }

    #[test]
    fn a_global_generation_bump_makes_every_result_stale() {
        let probes = [probe(10.0, 10.0), probe(20.0, 20.0)];
        let root: Rc<dyn UIElementExt> = vertical(&probes);
        let first = layout(&root, size(100.0, 100.0));
        invalidate_all_layout_caches();
        assert_eq!(layout(&root, size(100.0, 100.0)), first);
    }

    #[test]
    fn disabling_reuse_restores_the_full_pass() {
        let probes = [probe(10.0, 10.0), probe(20.0, 20.0)];
        let root: Rc<dyn UIElementExt> = vertical(&probes);
        let first = layout(&root, size(100.0, 100.0));
        set_layout_cache_enabled_for_test(false);
        let second = layout(&root, size(100.0, 100.0));
        set_layout_cache_enabled_for_test(true);
        assert_eq!(second, first);
    }

    #[test]
    fn reentrant_invalidation_follows_winui_measuring_self_rules() {
        let leaf = probe(10.0, 10.0);
        let root: Rc<dyn UIElementExt> = vertical(std::slice::from_ref(&leaf));
        layout(&root, size(100.0, 100.0));
        let cache = &leaf.as_ui_element().layout_cache;

        // While the element measures itself, its own invalidation is ignored (WinUI
        // `GetIsMeasuringSelf`): the Measure in progress is current.
        cache.begin_full_measure();
        cache.set_measuring_self(true);
        mark_measure_invalid(leaf.as_ui_element());
        cache.set_measuring_self(false);
        cache.finish_measure(size(100.0, f32::INFINITY), size(10.0, 10.0));
        assert!(!cache.needs_measure());

        // Outside its own Measure (for example during Arrange), the invalidation stands, puts
        // the ancestors on the dirty path, and the next pass re-measures the element.
        mark_measure_invalid(leaf.as_ui_element());
        assert!(cache.needs_measure());
        assert!(root.as_ui_element().layout_cache.needs_layout());
        layout(&root, size(100.0, 100.0));
        assert_eq!(calls(&leaf), 2);
    }

    #[test]
    fn collapsing_and_restoring_a_child_matches_a_full_pass() {
        assert_matches_full_pass(|probes| probes[1].set_visibility(Visibility::Collapsed));
        assert_matches_full_pass(|probes| {
            probes[1].set_visibility(Visibility::Collapsed);
            probes[1].set_visibility(Visibility::Visible);
        });
    }

    #[test]
    fn size_and_alignment_changes_match_a_full_pass() {
        assert_matches_full_pass(|probes| probes[2].set_width(5.0));
        assert_matches_full_pass(|probes| probes[0].set_margin(3.0));
        assert_matches_full_pass(|probes| {
            probes[1].set_vertical_alignment(VerticalAlignment::Bottom);
        });
    }

    /// A Grid with two Fixed(100) columns and one stretching child, laid out with reuse on.
    fn two_column_grid() -> (Rc<dyn UIElementExt>, Rc<MeasureProbe>) {
        let grid = Grid::new();
        grid.set_columns(vec![GridLength::Fixed(100.0), GridLength::Fixed(100.0)]);
        grid.set_rows(vec![GridLength::Fixed(50.0), GridLength::Fixed(50.0)]);
        let child = probe(10.0, 10.0);
        child.set_attached_if_changed("Grid", "column", 0i32);
        grid.children().add(child.clone());
        (grid, child)
    }

    #[test]
    fn changing_a_grid_cell_rearranges_the_child_like_a_full_pass() {
        // WinUI `CFrameworkElement::OnPropertyChanged` invalidates the parent Grid's Measure when
        // Grid.Row / Grid.Column changes; the child's DesiredSize alone is unchanged.
        let mutations: [&dyn Fn(&MeasureProbe); 3] = [
            &|child| {
                child.set_attached_if_changed("Grid", "column", 1i32);
            },
            &|child| {
                child.set_attached_if_changed("Grid", "row", 1i32);
            },
            &|child| child.set_attached("Grid", "column", 1i32),
        ];
        for mutate in mutations {
            let (root, child) = two_column_grid();
            layout(&root, size(200.0, 100.0));
            assert_eq!(child.arranged_offset(), Some(Point { x: 0.0, y: 0.0 }));
            mutate(&child);
            layout(&root, size(200.0, 100.0));
            let incremental = geometry(&*child);

            let (fresh_root, fresh_child) = two_column_grid();
            mutate(&fresh_child);
            set_layout_cache_enabled_for_test(false);
            layout(&fresh_root, size(200.0, 100.0));
            set_layout_cache_enabled_for_test(true);
            assert_eq!(incremental, geometry(&*fresh_child));
            assert_ne!(child.arranged_offset(), Some(Point { x: 0.0, y: 0.0 }));
        }
    }

    #[test]
    fn an_unchanged_grid_cell_does_not_invalidate_the_parent() {
        let (root, child) = two_column_grid();
        layout(&root, size(200.0, 100.0));
        assert!(!child.set_attached_if_changed("Grid", "column", 0i32));
        assert!(!root.as_ui_element().layout_cache.needs_layout());
    }

    #[test]
    fn an_arrange_invalidation_raised_during_a_dirty_path_walk_is_not_lost() {
        // The parent walks A, then B. B's arrange invalidates A, which the walk has already
        // passed; WinUI clears the path flag before walking, so the new flag survives.
        let a = probe(10.0, 10.0);
        let b = LayoutHookProbe::new(size(10.0, 10.0));
        let parent = VerticalLayout::new();
        parent.children().add(a.clone());
        parent.children().add(b.clone());
        let root: Rc<dyn UIElementExt> = parent;
        layout(&root, size(100.0, 100.0));
        let a_geometry = geometry(&*a);

        let a_for_hook = a.clone();
        *b.on_arrange.borrow_mut() = Some(Box::new(move || a_for_hook.invalidate_arrange()));
        b.invalidate_arrange();
        layout(&root, size(100.0, 100.0));

        assert_eq!(geometry(&*a), a_geometry);
        assert!(!root.as_ui_element().layout_cache.needs_layout());
    }

    #[test]
    fn a_measure_invalidation_raised_during_a_dirty_path_walk_is_not_lost() {
        let a = probe(10.0, 10.0);
        let b = LayoutHookProbe::new(size(10.0, 10.0));
        let parent = VerticalLayout::new();
        parent.children().add(a.clone());
        parent.children().add(b.clone());
        let root: Rc<dyn UIElementExt> = parent;
        layout(&root, size(100.0, 100.0));
        let a_geometry = geometry(&*a);

        let a_for_hook = a.clone();
        *b.on_measure.borrow_mut() = Some(Box::new(move || a_for_hook.invalidate_measure()));
        b.invalidate_measure();
        layout(&root, size(100.0, 100.0));

        assert_eq!(calls(&a), 2, "A is re-measured in the same layout_root");
        assert_eq!(geometry(&*a), a_geometry);
        assert!(!root.as_ui_element().layout_cache.needs_layout());
    }

    /// The cyclic Grid of the #288 review: Auto/Star rows and columns, a group-3 cell (Auto row,
    /// Star column) and a group-2 cell (Star row, Auto column) whose width depends on whether its
    /// height is infinite.
    fn cyclic_grid() -> (Rc<Grid>, Rc<HeightDependentProbe>, Rc<MeasureProbe>) {
        let grid = Grid::new();
        grid.set_rows(vec![GridLength::Auto, GridLength::Star(1.0)]);
        grid.set_columns(vec![GridLength::Auto, GridLength::Star(1.0)]);
        let group2 = HeightDependentProbe::new(size(40.0, 15.0), size(10.0, 15.0));
        group2.set_attached_if_changed("Grid", "row", 1i32);
        let group3 = probe(20.0, 12.0);
        group3.set_attached_if_changed("Grid", "column", 1i32);
        grid.children().add(group2.clone());
        grid.children().add(group3.clone());
        (grid, group2, group3)
    }

    #[test]
    fn a_cyclic_grid_arranges_its_auto_column_from_the_first_measurement() {
        // WinUI `CGrid::SetFinalSize` sizes the Auto column from the effective min size Measure
        // left on it: the first, width-contributing measurement (40), not the second (10).
        for enabled in [true, false] {
            set_layout_cache_enabled_for_test(enabled);
            let (grid, group2, group3) = cyclic_grid();
            let root: Rc<dyn UIElementExt> = grid.clone();
            layout(&root, size(200.0, 100.0));
            set_layout_cache_enabled_for_test(true);
            assert_eq!(grid.resolved_column_sizes(), vec![40.0, 160.0]);
            assert_eq!(group2.arranged_width(), Some(40.0));
            assert_eq!(group3.arranged_offset().map(|offset| offset.x), Some(40.0));
            assert_eq!(grid.measured_size().map(|size| size.width), Some(60.0));
        }
    }

    #[test]
    fn a_cyclic_grid_cell_is_remeasured_with_its_last_constraint_like_winui() {
        // WinUI `CUIElement::Measure` re-measures a dirty child at its PreviousConstraint, which
        // for a group-2 cell is the finite-height second measurement, and `CGrid::MeasureOverride`
        // ignores that measurement's width. A change to only the infinite-height width therefore
        // does not reach the Grid until something else re-runs its Measure, in WinUI as here.
        let (grid, group2, _) = cyclic_grid();
        let root: Rc<dyn UIElementExt> = grid.clone();
        layout(&root, size(200.0, 100.0));
        group2.at_infinite_height.set(size(80.0, 15.0));
        group2.invalidate_measure();
        let counts = layout(&root, size(200.0, 100.0));
        assert_eq!(counts.measure, 1, "only the cell: {counts:?}");
        assert_eq!(grid.resolved_column_sizes(), vec![40.0, 160.0]);

        // A Measure of the Grid itself picks the new width up.
        grid.invalidate_measure();
        layout(&root, size(200.0, 100.0));
        assert_eq!(grid.resolved_column_sizes(), vec![80.0, 120.0]);
        assert_eq!(grid.measured_size().map(|size| size.width), Some(100.0));
    }

    #[test]
    fn with_reuse_off_a_pending_measure_in_arrange_uses_the_final_size() {
        // The pre-#288 full pass measured an element whose measurement was missing with its
        // final size, not with its previous constraint.
        let leaf = probe(10.0, 10.0);
        set_layout_cache_enabled_for_test(false);
        leaf.measure(size(50.0, 50.0));
        leaf.invalidate_measure();
        leaf.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 60.0,
        });
        set_layout_cache_enabled_for_test(true);
        assert_eq!(leaf.last_available(), size(80.0, 60.0));
    }

    #[test]
    fn an_auto_columns_effective_min_wins_over_its_user_max() {
        // WinUI `CGrid::SetFinalSize`: max(effective min, min(user size, user max)), where an
        // Auto track's user size is its effective min.
        let grid = Grid::new();
        grid.set_columns(vec![GridLength::Auto, GridLength::Star(1.0)]);
        grid.set_column_constraints(vec![crate::layout::GridTrackConstraint {
            min: None,
            max: Some(50.0),
        }]);
        let auto = probe(80.0, 10.0);
        let star = probe(10.0, 10.0);
        star.set_attached_if_changed("Grid", "column", 1i32);
        grid.children().add(auto.clone());
        grid.children().add(star.clone());
        let root: Rc<dyn UIElementExt> = grid.clone();
        layout(&root, size(200.0, 100.0));
        assert_eq!(grid.resolved_column_sizes(), vec![80.0, 120.0]);
        assert_eq!(star.arranged_offset().map(|offset| offset.x), Some(80.0));

        let (rows, columns) = crate::layout::grid_arrange_track_sizes_from_measure(
            size(200.0, 100.0),
            &[GridLength::Auto],
            &[GridLength::Auto, GridLength::Star(1.0)],
            &[10.0],
            &[80.0, 0.0],
            &[],
            &[crate::layout::GridTrackConstraint {
                min: None,
                max: Some(50.0),
            }],
        );
        assert_eq!(rows, vec![10.0]);
        assert_eq!(columns, vec![80.0, 120.0]);
    }

    #[test]
    fn a_zero_weight_star_takes_its_min_and_leaves_the_rest_to_weighted_stars() {
        // WinUI `DistributeStarSpace`: 100 wide, 0* (min 30) and 1* (min 0) resolve to 30 / 70
        // in Measure and Arrange.
        let build = |with_child: bool| {
            let grid = Grid::new();
            grid.set_columns(vec![GridLength::Star(0.0), GridLength::Star(1.0)]);
            grid.set_column_constraints(vec![crate::layout::GridTrackConstraint {
                min: Some(30.0),
                max: None,
            }]);
            let child = probe(10.0, 10.0);
            if with_child {
                child.set_attached_if_changed("Grid", "column", 1i32);
                grid.children().add(child.clone());
            }
            (grid, child)
        };
        let (empty, _) = build(false);
        let root: Rc<dyn UIElementExt> = empty.clone();
        layout(&root, size(100.0, 50.0));
        assert_eq!(empty.resolved_column_sizes(), vec![30.0, 70.0]);

        let (grid, child) = build(true);
        let root: Rc<dyn UIElementExt> = grid.clone();
        layout(&root, size(100.0, 50.0));
        assert_eq!(grid.resolved_column_sizes(), vec![30.0, 70.0]);
        assert_eq!(child.last_available().width, 70.0, "Measure constraint");
        assert_eq!(child.arranged_offset().map(|offset| offset.x), Some(30.0));
        assert_eq!(child.arranged_width(), Some(70.0));

        let (rows, columns) = crate::layout::grid_arrange_track_sizes_from_measure(
            size(100.0, 50.0),
            &[GridLength::Auto],
            &[GridLength::Star(0.0), GridLength::Star(1.0)],
            &[0.0],
            &[30.0, 0.0],
            &[],
            &[],
        );
        assert_eq!(rows, vec![0.0]);
        assert_eq!(columns, vec![30.0, 70.0]);
    }

    #[test]
    fn a_child_measured_on_its_own_notifies_its_parent_like_winui() {
        // WinUI `MeasureInternal` calls the parent's `OnChildDesiredSizeChanged` after an
        // ordinary Measure that changes the DesiredSize, so the parent re-measures even though
        // the child is already valid when the parent's pass reaches it.
        let a = probe(10.0, 10.0);
        let b = probe(10.0, 10.0);
        let parent = vertical(&[a.clone(), b.clone()]);
        let root: Rc<dyn UIElementExt> = parent.clone();
        layout(&root, size(100.0, 100.0));
        let previous_constraint = a.as_ui_element().layout_cache.last_available.get().unwrap();

        a.set_height(15.0);
        a.measure(previous_constraint);
        layout(&root, size(100.0, 100.0));
        assert_eq!(b.arranged_offset().map(|offset| offset.y), Some(15.0));
        assert_eq!(parent.measured_size().map(|size| size.height), Some(25.0));
        assert!(!root.as_ui_element().layout_cache.needs_layout());

        // A clean pass still runs no override.
        let counts = layout(&root, size(100.0, 100.0));
        assert_eq!(counts, LayoutOverrideCounts::default());
    }

    fn arrange_columns(
        columns: &[GridLength],
        column_min_sizes: &[f32],
        width: f32,
        constraints: &[crate::layout::GridTrackConstraint],
    ) -> Vec<f32> {
        crate::layout::grid_arrange_track_sizes_from_measure(
            size(width, 10.0),
            &[GridLength::Auto],
            columns,
            &[0.0],
            column_min_sizes,
            &[],
            constraints,
        )
        .1
    }

    #[test]
    fn grid_arrange_shrinks_overflow_toward_effective_minima_like_winui() {
        // WinUI `SetFinalSize` + `DistributeStarSpace`: 100 wide, 1* (min 0) and 1* (min 90).
        // The first star takes half (50), the second its min (90); the 40 px overflow is taken
        // from the track with room above its min.
        let stars = [GridLength::Star(1.0), GridLength::Star(1.0)];
        assert_eq!(
            arrange_columns(&stars, &[0.0, 90.0], 100.0, &[]),
            vec![10.0, 90.0]
        );

        // Fixed and Auto tracks sit at their effective min, so they never shrink; the Grid
        // overflows instead.
        assert_eq!(
            arrange_columns(
                &[GridLength::Fixed(100.0), GridLength::Auto],
                &[100.0, 80.0],
                150.0,
                &[]
            ),
            vec![100.0, 80.0]
        );

        // A Star with a smaller max/weight ratio is resolved first (`SortDefinitionsForStar
        // SizeDistribution`): 1* (max 30) takes 30, the other 1* the remaining 70.
        assert_eq!(
            arrange_columns(
                &stars,
                &[0.0, 0.0],
                100.0,
                &[crate::layout::GridTrackConstraint {
                    min: None,
                    max: Some(30.0),
                }],
            ),
            vec![30.0, 70.0]
        );
    }
}
