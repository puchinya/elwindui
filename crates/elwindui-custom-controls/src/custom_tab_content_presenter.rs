use super::core::base::{Rect, Size};
use super::core::layout::Visibility;
use super::core::reactive::Subscription;
use super::core::ui::{ContentControlExt, ControlExt, UIElementExt};
use super::{CustomTabViewItem, weak_self_from_visual_owner};
#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::collections::HashMap;
use std::rc::Rc;

#[cfg(test)]
thread_local! {
    static CONTENT_STRUCTURAL_RECONCILIATION_COUNTS: RefCell<HashMap<usize, usize>> =
        RefCell::new(HashMap::new());
}

/// Resets `reconciling` back to `false` once the structural reconciliation it guards returns,
/// including on an unwinding panic — see `reconcile_contents`'s own doc comment.
struct ReconcilingGuard<'a>(&'a CustomTabContentPresenter);

impl Drop for ReconcilingGuard<'_> {
    fn drop(&mut self) {
        self.0.set_reconciling(false);
    }
}

// This module is private; `pub` only allows the component macro to name the
// state type in generated methods and does not expose it through the crate.
pub struct ContentEntry {
    item: std::rc::Weak<CustomTabViewItem>,
    /// The private page wrapper this entry's content is hosted in. The presenter collapses the
    /// wrapper of an unselected page, never the content itself, whose visibility stays owned by
    /// the application (WinUI's ContentPresenter plays the same role in a TabView).
    host: Rc<CustomTabPageHost>,
    content: Option<Rc<dyn UIElementExt>>,
    // Retained solely to keep the item-content subscription alive for this entry.
    #[allow(dead_code)]
    subscription: Subscription,
}

/// Private presenter that keeps every tab page content attached to the visual tree while showing
/// only the selected page: each page is hosted in a private wrapper and every unselected wrapper
/// is `Visibility::Collapsed`, so a hidden page keeps its state and native controls but is
/// excluded from layout, rendering, hit testing, focus and accessibility (#350).
#[elwindui::component(inherits Control)]
pub(crate) struct CustomTabContentPresenter {
    #[prop(default = Vec::new())]
    items: Vec<Rc<CustomTabViewItem>>,
    #[prop(default = 0)]
    selected_index: usize,
    #[state(default = Vec::new())]
    bound_items: Vec<std::rc::Weak<CustomTabViewItem>>,
    #[state(default = None)]
    presentation_state: Option<Rc<std::cell::RefCell<Vec<ContentEntry>>>>,
    #[state(default = None)]
    last_arranged_selected_index: Option<usize>,
    #[state(default = None)]
    last_arranged_size: Option<Size>,
    #[state(default = true)]
    structure_dirty: bool,
    #[state(default = false)]
    reconciling: bool,
    template: template_view!(|this: Self| {
        on_mount {
            this.reconcile_contents();
        }
        on_update(items, selected_index) {
            this.sync_property_update();
        }
        Grid {}
    }),
}

impl CustomTabContentPresenter {
    fn state(&self) -> Rc<std::cell::RefCell<Vec<ContentEntry>>> {
        if let Some(state) = self.presentation_state() {
            return state;
        }
        let state = Rc::new(std::cell::RefCell::new(Vec::new()));
        self.set_presentation_state(Some(state.clone()));
        state
    }

    pub(crate) fn reconcile_contents(&self) {
        if self.reconciling() {
            // `visual_collection.add`/`remove` below can synchronously re-enter this method:
            // WinUI3's relayout is synchronous, so adding a page's content can drive a full
            // `layout_root` pass that re-measures this same presenter before `bound_items`
            // reflects the update in progress. Without this guard that reentrant call would see
            // the same stale `bound_items` and repeat the whole structural reconciliation from
            // scratch, recursing without end and overflowing the stack. The in-progress call
            // below finishes the reconciliation; the reentrant one is a no-op.
            return;
        }
        let items = self.items();
        let unchanged = self.bound_items().len() == items.len()
            && self
                .bound_items()
                .iter()
                .zip(items.iter())
                .all(|(old, new)| old.upgrade().is_some_and(|old| Rc::ptr_eq(&old, new)));
        if unchanged {
            return;
        }

        self.set_reconciling(true);
        let _guard = ReconcilingGuard(self);

        #[cfg(test)]
        self.note_structural_reconciliation();

        let state = self.state();
        let old_entries = std::mem::take(&mut *state.borrow_mut());
        for entry in old_entries {
            entry.host.set_page(None);
            let host: Rc<dyn UIElementExt> = entry.host;
            self.as_ui_element().visual_collection.remove(&host);
        }
        let mut entries = Vec::with_capacity(items.len());
        for item in &items {
            // A tab item is also a templated ContentControl. Prepare its inherited content
            // surface before the stable presenter adopts the page visually; this preserves the
            // logical item parent while switching the content from direct to presenter display.
            item.__prepare_template_presentation();
            let content = item.__content_opt();
            let host = page_host();
            if let Some(content) = content.as_ref() {
                assert!(
                    content.visual_parent().is_none(),
                    "CustomTabContentPresenter cannot steal content owned by another visual parent"
                );
            }
            host.set_page(content.clone());
            self.as_ui_element().visual_collection.add(host.clone());
            let weak_presenter: std::rc::Weak<CustomTabContentPresenter> = self.weak_self();
            let weak_item: std::rc::Weak<CustomTabViewItem> = Rc::downgrade(item);
            let subscription = item.__subscribe_content_changed(Rc::new(move |replacement| {
                let presenter: Option<Rc<CustomTabContentPresenter>> = weak_presenter.upgrade();
                let item: Option<Rc<CustomTabViewItem>> = weak_item.upgrade();
                if let (Some(presenter), Some(item)) = (presenter, item) {
                    presenter.replace_item_content(&item, replacement);
                }
            }));
            entries.push(ContentEntry {
                item: Rc::downgrade(item),
                host,
                content,
                subscription,
            });
        }
        *state.borrow_mut() = entries;
        self.set_bound_items(items.iter().map(Rc::downgrade).collect());
        self.set_structure_dirty(true);
        self.set_last_arranged_selected_index(None);
        self.apply_page_visibility();
    }

    /// Shows the selected page's wrapper and collapses every other one. `set_visibility` skips an
    /// unchanged value, so a selection change touches only the previous and the current page.
    fn apply_page_visibility(&self) {
        let selected = self.selected_index();
        let hosts: Vec<Rc<CustomTabPageHost>> = self
            .state()
            .borrow()
            .iter()
            .map(|entry| entry.host.clone())
            .collect();
        // The state borrow ends first: on a synchronous-relayout backend a visibility change can
        // re-enter this presenter's measure pass.
        for (index, host) in hosts.iter().enumerate() {
            host.set_visibility(if index == selected {
                Visibility::Visible
            } else {
                Visibility::Collapsed
            });
        }
    }

    fn items_match_bound(&self) -> bool {
        let items = self.items();
        self.bound_items().len() == items.len()
            && self
                .bound_items()
                .iter()
                .zip(items.iter())
                .all(|(old, new)| old.upgrade().is_some_and(|old| Rc::ptr_eq(&old, new)))
    }

    fn sync_property_update(&self) {
        if !self.items_match_bound() {
            self.reconcile_contents();
        }
        self.apply_page_visibility();
        // A selected page may have a different desired size, but selecting it never changes the
        // retained content list or its subscriptions. The next measure touches only that page.
        self.invalidate_measure();
    }

    /// Forces the selected page to be arranged again after its retained presenter is reattached
    /// to a new visual parent (for example, when a containing template is refreshed for a theme
    /// change). The content entries themselves remain retained; only the stale arrangement cache
    /// is discarded.
    pub(crate) fn refresh_presentation(&self) {
        self.set_structure_dirty(true);
        self.set_last_arranged_selected_index(None);
        self.invalidate_measure();
    }

    fn replace_item_content(
        &self,
        item: &CustomTabViewItem,
        replacement: Option<Rc<dyn UIElementExt>>,
    ) {
        let state = self.state();
        let mut entries = state.borrow_mut();
        let Some(entry) = entries.iter_mut().find(|entry| {
            entry
                .item
                .upgrade()
                .is_some_and(|candidate: Rc<CustomTabViewItem>| {
                    std::ptr::eq(candidate.as_ref(), item)
                })
        }) else {
            return;
        };
        if entry.content.take().is_some() {
            entry.host.set_page(None);
        }
        if let Some(content) = replacement {
            assert!(
                content.visual_parent().is_none(),
                "CustomTabContentPresenter cannot steal replacement content"
            );
            entry.host.set_page(Some(content.clone()));
            entry.content = Some(content);
        }
        drop(entries);
        self.set_structure_dirty(true);
        self.set_last_arranged_selected_index(None);
        self.invalidate_measure();
    }

    fn selected_host(&self) -> Option<Rc<CustomTabPageHost>> {
        self.state()
            .borrow()
            .get(self.selected_index())
            .map(|entry| entry.host.clone())
    }

    #[cfg(test)]
    fn entries(&self) -> Vec<(usize, Option<Rc<dyn UIElementExt>>)> {
        self.state()
            .borrow()
            .iter()
            .enumerate()
            .map(|(index, entry)| (index, entry.content.clone()))
            .collect()
    }

    fn arrangement_is_valid(element: &dyn UIElementExt) -> bool {
        !element.participates_in_layout()
            || (element.arranged_offset().is_some()
                && element.arranged_width().is_some()
                && element.arranged_height().is_some()
                && element
                    .visual_children()
                    .iter()
                    .all(|child| Self::arrangement_is_valid(child.as_ref())))
    }

    fn weak_self(&self) -> std::rc::Weak<Self> {
        weak_self_from_visual_owner(self)
    }

    #[cfg(test)]
    fn note_structural_reconciliation(&self) {
        let key = self as *const Self as usize;
        CONTENT_STRUCTURAL_RECONCILIATION_COUNTS.with(|counts| {
            let mut counts = counts.borrow_mut();
            *counts.entry(key).or_default() += 1;
        });
    }

    #[cfg(test)]
    pub(crate) fn structural_reconciliation_count_for_test(&self) -> usize {
        let key = self as *const Self as usize;
        CONTENT_STRUCTURAL_RECONCILIATION_COUNTS
            .with(|counts| counts.borrow().get(&key).copied().unwrap_or(0))
    }

    #[cfg(test)]
    pub(crate) fn content_for_test(&self, index: usize) -> Option<Rc<dyn UIElementExt>> {
        self.entries()
            .get(index)
            .and_then(|(_, content)| content.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CustomTabView;
    use crate::core::ui::{GridExt, LayoutExt};
    use std::cell::{Cell, RefCell};

    #[elwindui_macros::class(inherits = elwindui_core::ui::UIElement)]
    struct LayoutProbe {
        measure_count: Cell<usize>,
        arrange_count: Cell<usize>,
        last_arranged_size: RefCell<Option<Size>>,
        reported_size: Size,
    }

    #[elwindui_macros::class]
    impl LayoutProbe {
        #[overrides]
        fn measure_override(&self, _available: Size) -> Size {
            self.measure_count.set(self.measure_count.get() + 1);
            self.reported_size
        }

        #[overrides]
        fn arrange_override(&self, final_size: Size) -> Size {
            self.arrange_count.set(self.arrange_count.get() + 1);
            *self.last_arranged_size.borrow_mut() = Some(final_size);
            final_size
        }

        fn construct(reported_size: Size) -> Self {
            Self {
                base: elwindui_core::ui::UIElement::construct(),
                measure_count: Cell::new(0),
                arrange_count: Cell::new(0),
                last_arranged_size: RefCell::new(None),
                reported_size,
            }
        }
    }

    impl LayoutProbe {
        fn reset_counts(&self) {
            self.measure_count.set(0);
            self.arrange_count.set(0);
        }
    }

    fn probe_view(count: usize) -> (Rc<CustomTabView>, Vec<Rc<LayoutProbe>>) {
        let view = CustomTabView::new_view();
        let mut probes = Vec::with_capacity(count);
        let mut items = Vec::with_capacity(count);
        for index in 0..count {
            let probe = LayoutProbe::new(Size {
                width: 40.0 + index as f32,
                height: 20.0,
            });
            let item = CustomTabViewItem::new_item();
            item.set_content(probe.clone());
            probes.push(probe);
            items.push(item);
        }
        view.replace_children(items);
        (view, probes)
    }

    #[test]
    fn selection_layout_measures_only_the_selected_page() {
        let (view, probes) = probe_view(8);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 320.0,
            height: 180.0,
        };
        crate::core::ui::layout_root(&root, size);
        for probe in &probes {
            probe.reset_counts();
        }

        assert!(view.select_index(7));
        crate::core::ui::layout_root(&root, size);

        assert!(probes[7].measure_count.get() > 0);
        assert!(
            probes[..7]
                .iter()
                .chain(probes[8..].iter())
                .all(|probe| probe.measure_count.get() == 0)
        );
    }

    #[test]
    fn selection_layout_arranges_only_the_selected_page_and_collapses_the_rest() {
        let (view, probes) = probe_view(4);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 320.0,
            height: 180.0,
        };
        crate::core::ui::layout_root(&root, size);
        for probe in &probes {
            probe.reset_counts();
        }

        assert!(view.select_index(2));
        crate::core::ui::layout_root(&root, size);

        assert_eq!(probes[2].last_arranged_size.borrow().unwrap().width, 320.0);
        assert_eq!(probes[2].last_arranged_size.borrow().unwrap().height, 140.0);
        for index in [0, 1, 3] {
            assert_eq!(probes[index].arrange_count.get(), 0);
        }
        // Every page stays attached; only the selected page's wrapper takes part in layout, so
        // a hidden page is out of rendering, hit testing and focus (#350).
        for (index, probe) in probes.iter().enumerate() {
            let host = probe.visual_parent().expect("the page stays attached");
            assert_eq!(host.participates_in_layout(), index == 2);
        }
    }

    /// #350: a focused control on a page that is deselected can no longer keep or take focus, and
    /// the application's own visibility of the page content is never written by the presenter.
    #[test]
    fn a_deselected_page_releases_focus_and_keeps_its_own_visibility() {
        use crate::core::focus::FocusTracker;
        use crate::core::input::FocusState;
        let (view, probes) = probe_view(2);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 320.0,
            height: 180.0,
        };
        crate::core::ui::layout_root(&root, size);
        let page: Rc<dyn UIElementExt> = probes[0].clone();
        page.as_ui_element().set_tab_stop(true);
        let focus = FocusTracker::new();
        assert!(focus.set_focus(&page, FocusState::Keyboard));

        assert!(view.select_index(1));
        crate::core::ui::layout_root(&root, size);
        assert!(!FocusTracker::can_focus(&page));
        assert!(focus.release_unreachable());
        assert!(!focus.set_focus(&page, FocusState::Programmatic));
        assert_eq!(page.visibility(), Visibility::Visible);

        assert!(view.select_index(0));
        crate::core::ui::layout_root(&root, size);
        assert!(focus.set_focus(&page, FocusState::Programmatic));
    }

    #[test]
    fn unchanged_selection_resizes_only_the_visible_page() {
        let (view, probes) = probe_view(4);
        let root: Rc<dyn UIElementExt> = view.clone();
        crate::core::ui::layout_root(
            &root,
            Size {
                width: 320.0,
                height: 180.0,
            },
        );
        for probe in &probes {
            probe.reset_counts();
        }
        crate::core::ui::layout_root(
            &root,
            Size {
                width: 400.0,
                height: 240.0,
            },
        );
        assert_eq!(
            *probes[0].last_arranged_size.borrow(),
            Some(Size {
                width: 400.0,
                height: 200.0
            })
        );
        assert_eq!(probes[0].arrange_count.get(), 1);
        assert!(
            probes[1..]
                .iter()
                .all(|probe| probe.arrange_count.get() == 0)
        );
    }

    #[test]
    fn unchanged_page_size_restores_invalidated_selected_arrangement() {
        let (view, probes) = probe_view(4);
        let root: Rc<dyn UIElementExt> = view.clone();
        let size = Size {
            width: 320.0,
            height: 180.0,
        };
        crate::core::ui::layout_root(&root, size);
        for probe in &probes {
            probe.reset_counts();
        }
        // Docking invalidates its containing visual subtree after a splitter commit.
        // The final page size can match the last interactive preview exactly.
        probes[0].invalidate_measure();
        assert_eq!(probes[0].arranged_width(), None);
        crate::core::ui::layout_root(&root, size);
        assert_eq!(probes[0].arranged_width(), Some(320.0));
        assert_eq!(probes[0].arranged_height(), Some(140.0));
        assert_eq!(probes[0].arrange_count.get(), 1);
        assert!(
            probes[1..]
                .iter()
                .all(|probe| probe.arrange_count.get() == 0)
        );
    }

    #[test]
    fn unchanged_page_size_restores_invalidated_nested_content() {
        let view = CustomTabView::new_view();
        let page = crate::core::ui::Grid::new();
        let probe = LayoutProbe::new(Size {
            width: 40.0,
            height: 20.0,
        });
        page.set_rows(vec![crate::core::layout::GridLength::Star(1.0)]);
        page.set_columns(vec![crate::core::layout::GridLength::Star(1.0)]);
        page.children().add(probe.clone());
        let item = CustomTabViewItem::new_item();
        item.set_content(page);
        view.replace_children(vec![item]);
        let root: Rc<dyn UIElementExt> = view;
        let size = Size {
            width: 320.0,
            height: 180.0,
        };
        crate::core::ui::layout_root(&root, size);
        probe.reset_counts();
        probe.invalidate_measure();
        crate::core::ui::layout_root(&root, size);
        assert_eq!(probe.arranged_width(), Some(320.0));
        assert_eq!(probe.arranged_height(), Some(140.0));
        assert_eq!(probe.arrange_count.get(), 1);
    }

    #[test]
    fn selection_updates_do_not_rebuild_content_entries() {
        let presenter = CustomTabContentPresenter::new();
        let items = (0..4)
            .map(|_| CustomTabViewItem::new_item())
            .collect::<Vec<_>>();
        presenter.set_items(items);
        presenter.reconcile_contents();
        let structural_count = presenter.structural_reconciliation_count_for_test();

        presenter.set_selected_index(3);
        presenter.set_selected_index(1);

        assert_eq!(
            presenter.structural_reconciliation_count_for_test(),
            structural_count
        );
    }

    /// Issue #231: on a backend whose relayout is synchronous (WinUI3), the
    /// `visual_collection.add` calls below can synchronously re-enter this same presenter's
    /// `measure_override` -> `reconcile_contents` before `bound_items` reflects the update already
    /// in progress. Without the `reconciling` guard, the reentrant call sees the same stale
    /// `bound_items`, repeats the whole structural reconciliation, and so does the relayout that
    /// repetition triggers, recursing without bound (a real stack overflow in production — observed
    /// on `custom-controls-demo`). The reentrant host below caps its own recursion so a
    /// reintroduction of the bug fails the assertion instead of overflowing this test's own stack.
    #[test]
    fn reconcile_contents_does_not_repeat_when_a_synchronous_relayout_reenters_it() {
        use elwindui_core::ui::{InvalidationKind, RelayoutHost};

        struct ReenteringRelayoutHost {
            presenter: RefCell<Option<Rc<CustomTabContentPresenter>>>,
            depth: Cell<u32>,
        }
        impl RelayoutHost for ReenteringRelayoutHost {
            fn request_relayout(&self, _dirty_group_id: u64, _kind: InvalidationKind) {
                let depth = self.depth.get();
                if depth >= 4 {
                    return;
                }
                self.depth.set(depth + 1);
                if let Some(presenter) = self.presenter.borrow().clone() {
                    presenter.measure(Size {
                        width: 200.0,
                        height: 100.0,
                    });
                }
                self.depth.set(depth);
            }
        }

        let presenter = CustomTabContentPresenter::new();
        let items = (0..2)
            .map(|_| CustomTabViewItem::new_item())
            .collect::<Vec<_>>();
        presenter.set_items(items);

        let host = Rc::new(ReenteringRelayoutHost {
            presenter: RefCell::new(None),
            depth: Cell::new(0),
        });
        *host.presenter.borrow_mut() = Some(presenter.clone());
        presenter.as_ui_element().set_invalidate_host(Some(host));

        presenter.reconcile_contents();

        assert_eq!(
            presenter.structural_reconciliation_count_for_test(),
            1,
            "a synchronous relayout re-entering this presenter's own measure pass must not repeat \
             structural reconciliation"
        );
    }
}

/// The private wrapper of one tab page: it presents the page content as its only Visual child
/// (the content's logical parent stays its `CustomTabViewItem`), stretches it over the presenter
/// rect and clips it there. The presenter collapses an unselected wrapper; the content's own
/// visibility and clip stay as the application set them.
#[elwindui_macros::class(inherits = elwindui_core::ui::UIElement)]
pub(crate) struct CustomTabPageHost {}

#[elwindui_macros::class]
impl CustomTabPageHost {
    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let mut desired = Size::default();
        for child in self.visual_children() {
            child.measure(available);
            let size = child.measured_size().unwrap_or_default();
            desired.width = desired.width.max(size.width);
            desired.height = desired.height.max(size.height);
        }
        desired
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        for child in self.visual_children() {
            child.arrange(Rect {
                x: 0.0,
                y: 0.0,
                width: final_size.width,
                height: final_size.height,
            });
        }
        final_size
    }

    fn construct() -> Self {
        Self {
            base: elwindui_core::ui::UIElement::construct(),
        }
    }
}

impl CustomTabPageHost {
    fn set_page(&self, content: Option<Rc<dyn UIElementExt>>) {
        let visuals = &self.as_ui_element().visual_collection;
        for old in self.visual_children() {
            visuals.remove(&old);
        }
        if let Some(content) = content {
            visuals.add(content);
        }
    }
}

fn page_host() -> Rc<CustomTabPageHost> {
    let host = CustomTabPageHost::new();
    host.set_clip_to_bounds(Some(true));
    host
}

#[elwindui::component]
impl CustomTabContentPresenter {
    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        self.reconcile_contents();
        if let Some(root) = self.__template_root() {
            root.measure(available);
        }
        let Some(host) = self.selected_host() else {
            return Size::default();
        };
        host.measure(available);
        host.measured_size().unwrap_or_default()
    }

    #[overrides]
    fn arrange_override(&self, final_size: Size) -> Size {
        self.reconcile_contents();
        if let Some(root) = self.__template_root() {
            root.arrange(Rect {
                x: 0.0,
                y: 0.0,
                width: final_size.width.max(0.0),
                height: final_size.height.max(0.0),
            });
        }
        let full_rect = Rect {
            x: 0.0,
            y: 0.0,
            width: final_size.width.max(0.0),
            height: final_size.height.max(0.0),
        };
        // Collapsed (unselected) page wrappers take no part in layout; only the selected one is
        // arranged, and only when it changed, resized, or lost its arrangement.
        let selected = self.selected_index();
        let previous = self.last_arranged_selected_index();
        if let Some(host) = self.selected_host() {
            // A splitter commit or a descendant property can invalidate arrangement while
            // the selected page and its final size remain unchanged. Cached size alone is
            // insufficient to skip the selected subtree's arrange pass.
            if self.structure_dirty()
                || previous != Some(selected)
                || self.last_arranged_size() != Some(final_size)
                || !Self::arrangement_is_valid(host.as_ref())
            {
                host.arrange(full_rect);
            }
        }
        self.set_last_arranged_selected_index(Some(selected));
        self.set_last_arranged_size(Some(final_size));
        self.set_structure_dirty(false);
        final_size
    }
}
