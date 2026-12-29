use crate::graphics::RenderTree;
use crate::input::{FocusState, RoutedEventArgs};
use crate::ui::UIElementExt;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// See docs/design/runtime/input_focus_design.md. `Up`/`Down`/`Left`/`Right` are declared for API
/// completeness but not yet implemented by `FocusTracker::move_focus` — 2D spatial navigation needs
/// each tab stop's own arranged rect, which isn't threaded through here yet. Only `Next`/`Previous`
/// (`Tab`/`Shift+Tab`) are wired, via `KeyboardDispatcher::handle_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDirection {
    Next,
    Previous,
    Up,
    Down,
    Left,
    Right,
}

/// `scope`'s own subtree (`scope` included), depth-first over `visual_children()`, filtered to
/// `is_tab_stop()` elements only, ordered by `(focus_order().unwrap_or(i32::MAX), encounter order)`
/// — WinUI3's tab order, without needing any element to declare `#[focus(order: ..)]` at all (tree
/// order alone is a legitimate default, matching WinUI3's own "unset TabIndex falls back to
/// visual/declaration order" behavior). A non-participating element (`UIElementExt::
/// participates_in_layout` — currently `Visibility::Collapsed`) prunes its whole subtree from tab
/// order, the same way it's pruned from `build_render_group`/hit-testing: `tab_order` is
/// recomputed fresh on every `Tab` press (there's no cached order to go stale), so this stays
/// correct across visibility changes without any extra invalidation plumbing. An element with
/// `skips_descendant_tab_stops` keeps its own place and leaves out its descendants.
fn tab_order(scope: &Rc<dyn UIElementExt>) -> Vec<Rc<dyn UIElementExt>> {
    fn walk(elem: &Rc<dyn UIElementExt>, out: &mut Vec<Rc<dyn UIElementExt>>) {
        if !elem.participates_in_layout() {
            return;
        }
        if elem.is_tab_stop() {
            out.push(Rc::clone(elem));
        }
        if elem.as_ui_element().skips_descendant_tab_stops.get() {
            return;
        }
        for child in elem.visual_children() {
            walk(&child, out);
        }
    }
    let mut out = Vec::new();
    walk(scope, &mut out);
    out.sort_by_key(|e| e.focus_order().unwrap_or(i32::MAX));
    out
}

/// The element `Tab` moves on from while `focused` has focus: the outermost ancestor whose
/// descendants the tab order leaves out, or `focused` itself.
fn tab_origin(focused: Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
    let mut origin = Rc::clone(&focused);
    let mut current = focused.visual_parent();
    while let Some(node) = current {
        if node.as_ui_element().skips_descendant_tab_stops.get() {
            origin = Rc::clone(&node);
        }
        current = node.visual_parent();
    }
    origin
}

/// Whether `elem` and every visual ancestor participate in layout (none is
/// `Visibility::Collapsed` or exiting).
fn is_reachable(elem: &Rc<dyn UIElementExt>) -> bool {
    let mut current = Some(Rc::clone(elem));
    while let Some(node) = current {
        if !node.participates_in_layout() {
            return false;
        }
        current = node.visual_parent();
    }
    true
}

/// Tracks which element (if any) currently has keyboard focus within a hosted tree — the
/// `Rc<dyn UIElementExt>`-based counterpart to `elwindui_core::input::PointerDispatcher`, and the
/// concrete runtime backing for `docs/design/runtime/input_focus_design.md`. Owned by
/// `KeyboardDispatcher` (one per hosted tree), the same "host owns exactly one instance" pattern
/// `PointerDispatcher` already uses. Deliberately not keyed by an `ElementId` string — see
/// docs/design/runtime/ui_tree_design.md's note that a string-id-based `find_by_id` is
/// intentionally not provided, so an id-keyed API would have no way to resolve back to a real tree
/// node in the first place.
#[derive(Default)]
pub struct FocusTracker {
    focused: RefCell<Option<Rc<dyn UIElementExt>>>,
    /// Innermost (most recently pushed) scope last — `Dialog`-style focus traps push their own
    /// root here (`docs/specs/ui_spec.md`, not yet implemented) so `tab_order`/
    /// `move_focus` stay confined to that subtree until popped. Unused until some builtin actually
    /// calls `push_trap`.
    trap_stack: RefCell<Vec<Rc<dyn UIElementExt>>>,
}

impl FocusTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn focused(&self) -> Option<Rc<dyn UIElementExt>> {
        self.focused.borrow().clone()
    }

    /// Whether `target` may receive focus: it is a tab stop (`UIElementExt::is_tab_stop`) and
    /// neither it nor any visual ancestor is excluded from layout (`participates_in_layout`,
    /// e.g. `Visibility::Collapsed`) — WinUI3's `Control.Focus` returns `false` for a collapsed
    /// control or one inside a collapsed parent. The same reachability rule `tab_order` and
    /// shortcut dispatch already apply.
    pub fn can_focus(target: &Rc<dyn UIElementExt>) -> bool {
        target.is_tab_stop() && is_reachable(target)
    }

    /// Clears focus when the focused element has since become unreachable (it or an ancestor was
    /// collapsed), the way WinUI3 moves focus away from a control that is collapsed while focused,
    /// so no further keyboard input is routed to a hidden element. Returns whether it cleared.
    pub fn release_unreachable(&self) -> bool {
        let unreachable = self
            .focused
            .borrow()
            .as_ref()
            .is_some_and(|focused| !is_reachable(focused));
        if unreachable {
            self.clear_focus();
        }
        unreachable
    }

    /// Moves focus to `target`. Returns `false` (and does nothing) if `target` cannot take focus
    /// (`Self::can_focus`: not a tab stop, or collapsed itself or under a collapsed ancestor) —
    /// matching WinUI3's `Control.Focus` returning `false` for a non-focusable control. On success, fires `on_lost_focus` (non-bubbling, `dispatch_direct`)
    /// at the previously-focused element (if any) with its own `focus_state` reset to `Unfocused`
    /// first, then `on_got_focus` at `target` with its `focus_state` set to `state` first — matching
    /// real `GotFocus`/`LostFocus`, where the property is already updated by the time the handler
    /// observes it. A no-op (returns `true`) if `target` is already the focused element.
    pub fn set_focus(&self, target: &Rc<dyn UIElementExt>, state: FocusState) -> bool {
        if !Self::can_focus(target) {
            return false;
        }
        if self
            .focused
            .borrow()
            .as_ref()
            .is_some_and(|f| Rc::ptr_eq(f, target))
        {
            return true;
        }
        let previous = self.focused.borrow_mut().take();
        if let Some(previous) = &previous {
            previous.set_focus_state(FocusState::Unfocused);
            crate::ui::dispatch_direct(previous, "on_lost_focus", &(), &RoutedEventArgs::default());
        }
        target.set_focus_state(state);
        *self.focused.borrow_mut() = Some(Rc::clone(target));
        crate::ui::dispatch_direct(target, "on_got_focus", &(), &RoutedEventArgs::default());
        true
    }

    /// Unfocuses the current element (if any), firing `on_lost_focus` the same way `set_focus`
    /// does when replacing a previous focus.
    pub fn clear_focus(&self) {
        let previous = self.focused.borrow_mut().take();
        if let Some(previous) = &previous {
            previous.set_focus_state(FocusState::Unfocused);
            crate::ui::dispatch_direct(previous, "on_lost_focus", &(), &RoutedEventArgs::default());
        }
    }

    /// Clears focus only when the currently-focused element belongs to `subtree`.
    pub fn clear_focus_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool {
        let Some(focused) = self.focused() else {
            return false;
        };
        let mut current = Some(focused);
        while let Some(element) = current {
            if Rc::ptr_eq(&element, subtree) {
                self.clear_focus();
                return true;
            }
            current = element.visual_parent();
        }
        false
    }

    pub fn push_trap(&self, scope: Rc<dyn UIElementExt>) {
        self.trap_stack.borrow_mut().push(scope);
    }

    pub fn pop_trap(&self) {
        self.trap_stack.borrow_mut().pop();
    }

    /// Computes `tab_order()` over the current trap scope (if any) or `root`, and moves focus to
    /// the next/previous entry relative to the currently-focused element — wrapping around at
    /// either end. If nothing is currently focused, moves to the first (`Next`) or last
    /// (`Previous`) tab stop. `Up`/`Down`/`Left`/`Right` are not yet implemented (see
    /// `FocusDirection`'s own doc comment) and always return `false`. Always focuses with
    /// `FocusState::Keyboard`. Returns `false` if there is no tab stop to move to.
    pub fn move_focus(&self, root: &Rc<dyn UIElementExt>, direction: FocusDirection) -> bool {
        let scope = self
            .trap_stack
            .borrow()
            .last()
            .cloned()
            .unwrap_or_else(|| Rc::clone(root));
        let order = tab_order(&scope);
        if order.is_empty() {
            return false;
        }
        let focused = self.focused();
        let current = focused.clone().map(tab_origin);
        // `Shift+Tab` from inside such an element goes to the element itself, which precedes its
        // content.
        if direction == FocusDirection::Previous
            && let (Some(focused), Some(origin)) = (&focused, &current)
            && !Rc::ptr_eq(focused, origin)
            && order.iter().any(|stop| Rc::ptr_eq(stop, origin))
        {
            return self.set_focus(origin, FocusState::Keyboard);
        }
        let next = match direction {
            FocusDirection::Next => {
                let index = current
                    .as_ref()
                    .and_then(|c| order.iter().position(|e| Rc::ptr_eq(e, c)));
                match index {
                    Some(i) => &order[(i + 1) % order.len()],
                    None => &order[0],
                }
            }
            FocusDirection::Previous => {
                let index = current
                    .as_ref()
                    .and_then(|c| order.iter().position(|e| Rc::ptr_eq(e, c)));
                match index {
                    Some(i) => &order[(i + order.len() - 1) % order.len()],
                    None => order.last().expect("checked non-empty above"),
                }
            }
            FocusDirection::Up
            | FocusDirection::Down
            | FocusDirection::Left
            | FocusDirection::Right => return false,
        };
        self.set_focus(next, FocusState::Keyboard)
    }
}

/// Bridges a native leaf's own OS focus-in notification (AppKit's `NSWindow.makeFirstResponder:`,
/// WinUI3's `FrameworkElement.GotFocus`) into `FocusTracker`. `owner_id` is the focused native
/// widget's `RenderCommand::NativeControl::owner_id`, resolved back to the owning element via
/// `RenderTree::visual_index` — the same reverse lookup either backend would otherwise have to
/// duplicate itself. Each backend's own OS-level detection mechanism is necessarily backend-specific
/// (there is no portable "did this widget become first responder" signal), but what happens once
/// that's detected is identical, so it lives here once rather than in each backend crate.
/// Resolves `owner_id` to its owning element via `RenderTree::visual_index` — the lookup half of
/// what used to be `native_focus_gained`'s whole job, split out so a caller can drop its own
/// (backend-local) `RenderTree` borrow *before* calling `native_focus_gained`. `FocusTracker::
/// set_focus` dispatches `on_got_focus`, which runs arbitrary user code — including code that can
/// re-enter the very `RenderTree` a caller might otherwise still be holding borrowed, e.g. an
/// observable field bound to some other element synchronously calling `RelayoutHost::
/// request_relayout`, which itself needs to `borrow_mut()` the render tree to mark it dirty. Both
/// backends' own focus-gained call sites resolve through this function first, let that borrow end,
/// then call `native_focus_gained` separately — see `elwindui_backend_appkit::inner::
/// ElwinduiWindow::make_first_responder`'s own doc comment for the concrete crash this avoids.
pub fn resolve_native_focus_target(
    render_tree: &RenderTree,
    owner_id: u64,
) -> Option<Rc<dyn UIElementExt>> {
    render_tree
        .visual_index
        .get(&owner_id)
        .and_then(Weak::upgrade)
}

pub fn native_focus_gained(target: &Rc<dyn UIElementExt>, focus: &FocusTracker, state: FocusState) {
    focus.set_focus(target, state);
}

/// The counterpart to `native_focus_gained` for a native leaf's own OS focus-out notification.
/// Only clears if the currently-focused element is still the one identified by `owner_id` — a
/// focus-out notification for a widget that isn't the current focus target anymore (e.g. focus has
/// already moved to a different element by the time this fires) must not clobber that newer focus.
pub fn native_focus_lost(focus: &FocusTracker, owner_id: u64) {
    if focus
        .focused()
        .is_some_and(|f| f.render_group_id() == owner_id)
    {
        focus.clear_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{LayoutExt, VerticalLayout};

    fn tab_stop() -> Rc<VerticalLayout> {
        let node = VerticalLayout::new();
        node.set_tab_stop(true);
        node
    }

    #[test]
    fn set_focus_then_focused_round_trips() {
        let tracker = FocusTracker::new();
        let target: Rc<dyn UIElementExt> = tab_stop();
        assert!(tracker.set_focus(&target, FocusState::Programmatic));
        let focused = tracker.focused().expect("should be focused");
        assert!(Rc::ptr_eq(&focused, &target));
        assert_eq!(target.focus_state(), FocusState::Programmatic);
    }

    #[test]
    fn an_element_can_leave_its_descendants_out_of_the_tab_order() {
        let (before, list, inner, after) = (tab_stop(), tab_stop(), tab_stop(), tab_stop());
        let root = VerticalLayout::new();
        list.children().add(inner.clone());
        for child in [&before, &list, &after] {
            root.children().add(child.clone());
        }
        let root: Rc<dyn UIElementExt> = root;
        let tracker = FocusTracker::new();
        let moved = |direction, expected: &Rc<VerticalLayout>| {
            assert!(tracker.move_focus(&root, direction));
            let expected: Rc<dyn UIElementExt> = expected.clone();
            assert!(Rc::ptr_eq(&tracker.focused().unwrap(), &expected));
        };
        for stop in [&before, &list, &inner, &after] {
            moved(FocusDirection::Next, stop);
        }
        list.as_ui_element().skips_descendant_tab_stops.set(true);
        for stop in [&before, &list, &after] {
            moved(FocusDirection::Next, stop);
        }
        for stop in [&list, &before] {
            moved(FocusDirection::Previous, stop);
        }
        let inner: Rc<dyn UIElementExt> = inner;
        assert!(tracker.set_focus(&inner, FocusState::Pointer));
        moved(FocusDirection::Next, &after);
        assert!(tracker.set_focus(&inner, FocusState::Pointer));
        moved(FocusDirection::Previous, &list);
    }

    #[test]
    fn set_focus_rejects_non_tab_stop() {
        let tracker = FocusTracker::new();
        let target: Rc<dyn UIElementExt> = VerticalLayout::new();
        assert!(!tracker.set_focus(&target, FocusState::Programmatic));
        assert!(tracker.focused().is_none());
    }

    /// Regression test for the crash `examples/controls-demo`'s TextBox tab hit on every click:
    /// both backends used to resolve+call in one step —
    /// `if let Some(rt) = render_tree.borrow().as_ref() { native_focus_gained(rt, ..) }` — holding
    /// the `RenderTree` `RefCell` borrowed for the whole call. `native_focus_gained` dispatches
    /// `on_got_focus`, which can run arbitrary user code; here that handler calls `leaf.invalidate()`,
    /// which reaches a `RelayoutHost::request_relayout` that itself needs `render_tree.borrow_mut()`
    /// to mark the tree dirty — exactly what `AppKitRelayoutHost`/its WinUI3 mirror do synchronously
    /// (only the actual native layout pass is deferred). With the old one-step call, that
    /// `borrow_mut()` would panic with `BorrowMutError`. This test wires the same shape through the
    /// current two-step API (`resolve_native_focus_target` then `native_focus_gained`, matching both
    /// backends' fixed call sites) and asserts it completes without panicking.
    #[test]
    fn native_focus_gained_survives_a_got_focus_handler_that_triggers_relayout() {
        use crate::graphics::{RenderGroup, RenderTree};

        struct ReentrantRelayoutHost {
            render_tree: Rc<RefCell<Option<RenderTree>>>,
        }
        impl crate::ui::RelayoutHost for ReentrantRelayoutHost {
            fn request_relayout(&self, dirty_group_id: u64, _kind: crate::ui::InvalidationKind) {
                if let Some(rt) = self.render_tree.borrow_mut().as_mut() {
                    rt.mark_dirty(dirty_group_id);
                }
            }
        }

        let leaf = tab_stop();
        let owner_id = leaf.as_ui_element().render_group_id;

        let render_tree = Rc::new(RefCell::new(Some(RenderTree {
            root: RenderGroup::new(owner_id, crate::base::Point { x: 0.0, y: 0.0 }, None),
            group_paths: std::collections::HashMap::new(),
            visual_index: std::collections::HashMap::new(),
        })));
        let leaf_dyn: Rc<dyn UIElementExt> = Rc::clone(&leaf) as Rc<dyn UIElementExt>;
        render_tree
            .borrow_mut()
            .as_mut()
            .unwrap()
            .visual_index
            .insert(owner_id, Rc::downgrade(&leaf_dyn));

        leaf.as_ui_element()
            .set_invalidate_host(Some(Rc::new(ReentrantRelayoutHost {
                render_tree: Rc::clone(&render_tree),
            })));
        let leaf_for_handler = Rc::clone(&leaf);
        leaf.register_routed_handler::<()>(
            "on_got_focus",
            Box::new(move |_, _| {
                leaf_for_handler.invalidate();
            }),
        );

        let focus = FocusTracker::new();

        // The fixed two-step call: resolve while briefly borrowed, then call `native_focus_gained`
        // only after that borrow has ended (see this test's own doc comment).
        let target = render_tree
            .borrow()
            .as_ref()
            .and_then(|rt| resolve_native_focus_target(rt, owner_id));
        let target = target.expect("visual_index should resolve the leaf");
        native_focus_gained(&target, &focus, FocusState::Pointer);

        assert!(Rc::ptr_eq(&focus.focused().unwrap(), &leaf_dyn));
    }

    #[test]
    fn move_focus_next_cycles_and_wraps() {
        let root = VerticalLayout::new();
        let a = tab_stop();
        let b = tab_stop();
        root.children().add(a.clone());
        root.children().add(b.clone());
        let root: Rc<dyn UIElementExt> = root;

        let tracker = FocusTracker::new();
        assert!(tracker.move_focus(&root, FocusDirection::Next));
        let a_dyn: Rc<dyn UIElementExt> = a.clone();
        assert!(Rc::ptr_eq(&tracker.focused().unwrap(), &a_dyn));

        assert!(tracker.move_focus(&root, FocusDirection::Next));
        let b_dyn: Rc<dyn UIElementExt> = b.clone();
        assert!(Rc::ptr_eq(&tracker.focused().unwrap(), &b_dyn));

        assert!(tracker.move_focus(&root, FocusDirection::Next));
        assert!(Rc::ptr_eq(&tracker.focused().unwrap(), &a_dyn));
    }

    #[test]
    fn move_focus_skips_a_collapsed_tab_stop() {
        use crate::layout::Visibility;

        let root = VerticalLayout::new();
        let a = tab_stop();
        a.as_ui_element().set_visibility(Visibility::Collapsed);
        let b = tab_stop();
        root.children().add(a.clone());
        root.children().add(b.clone());
        let root: Rc<dyn UIElementExt> = root;

        let tracker = FocusTracker::new();
        let b_dyn: Rc<dyn UIElementExt> = b.clone();
        assert!(tracker.move_focus(&root, FocusDirection::Next));
        assert!(
            Rc::ptr_eq(&tracker.focused().unwrap(), &b_dyn),
            "the Collapsed tab stop must be pruned from tab order entirely, landing on `b` first"
        );

        // Wraps straight back to `b` — `a` never re-enters tab order just because focus cycled.
        assert!(tracker.move_focus(&root, FocusDirection::Next));
        assert!(Rc::ptr_eq(&tracker.focused().unwrap(), &b_dyn));
    }
}
