use crate::base::{Point, Rect};
use crate::graphics::RenderTree;
use crate::input::{FocusState, RoutedEventArgs};
use crate::ui::{FocusHost, UIElementExt, hosted_content, hosting_owner};
use std::cell::{Cell, RefCell};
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

/// One position in a host's own tab order: a tab stop, an owner of nested hosted trees, or both.
struct TabEntry {
    element: Rc<dyn UIElementExt>,
    is_stop: bool,
    hosted: Vec<Rc<dyn UIElementExt>>,
}

/// The tab order of a traversal scope, across nested hosts.
struct TabOrder {
    stops: Vec<Rc<dyn UIElementExt>>,
    /// Where the block of the host that received the key starts in `stops`.
    key_host_start: usize,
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
///
/// The content of an active nested host follows its owner as one block. Each host is sorted before
/// its nested blocks are expanded, so a `focus_order` inside nested content never moves it among
/// the elements outside.
fn tab_order(scope: &Rc<dyn UIElementExt>, key_root: &Rc<dyn UIElementExt>) -> TabOrder {
    fn walk(elem: &Rc<dyn UIElementExt>, out: &mut Vec<TabEntry>) {
        if !elem.participates_in_layout() {
            return;
        }
        let skips_descendants = elem.as_ui_element().skips_descendant_tab_stops.get();
        let hosted = if skips_descendants {
            Vec::new()
        } else {
            let mut hosted = hosted_content(elem);
            hosted.retain(is_active_root);
            hosted
        };
        let is_stop = elem.is_tab_stop();
        if is_stop || !hosted.is_empty() {
            out.push(TabEntry {
                element: Rc::clone(elem),
                is_stop,
                hosted,
            });
        }
        if skips_descendants {
            return;
        }
        for child in elem.visual_children() {
            walk(&child, out);
        }
    }
    fn expand(scope: &Rc<dyn UIElementExt>, key_root: &Rc<dyn UIElementExt>, order: &mut TabOrder) {
        if Rc::ptr_eq(scope, key_root) {
            order.key_host_start = order.stops.len();
        }
        let mut entries = Vec::new();
        walk(scope, &mut entries);
        entries.sort_by_key(|entry| entry.element.focus_order().unwrap_or(i32::MAX));
        for entry in entries {
            if entry.is_stop {
                order.stops.push(entry.element);
            }
            for root in &entry.hosted {
                expand(root, key_root, order);
            }
        }
    }
    let mut order = TabOrder {
        stops: Vec::new(),
        key_host_start: 0,
    };
    expand(scope, key_root, &mut order);
    order
}

fn focus_host(root: &Rc<dyn UIElementExt>) -> Option<Rc<dyn FocusHost>> {
    root.as_ui_element().focus_host.borrow().clone()
}

/// Whether the host presenting the tree rooted at `root` is active.
fn is_active_root(root: &Rc<dyn UIElementExt>) -> bool {
    focus_host(root).is_none_or(|host| host.is_active())
}

/// The Visual root of the tree `elem` is in.
fn visual_root(elem: &Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
    let mut root = Rc::clone(elem);
    while let Some(parent) = root.visual_parent() {
        root = parent;
    }
    root
}

/// The trackers of the host presenting the tree rooted at `root` and of every host nested in it,
/// inactive ones included.
fn trackers_from(root: &Rc<dyn UIElementExt>) -> Vec<Rc<FocusTracker>> {
    let mut trackers = Vec::new();
    let mut roots = vec![Rc::clone(root)];
    while let Some(root) = roots.pop() {
        trackers.extend(focus_host(&root).and_then(|host| host.focus_tracker()));
        let mut pending = vec![root];
        while let Some(elem) = pending.pop() {
            roots.extend(hosted_content(&elem));
            pending.extend(elem.visual_children());
        }
    }
    trackers
}

/// The trackers of every host in the window `elem` is in, inactive nested hosts included.
fn window_trackers(elem: &Rc<dyn UIElementExt>) -> Vec<Rc<FocusTracker>> {
    let mut root = visual_root(elem);
    while let Some(owner) = hosting_owner(&root) {
        root = visual_root(&owner);
    }
    trackers_from(&root)
}

/// The focused element of the window `elem` is in, in whichever of its nested hosts.
fn window_focus(elem: &Rc<dyn UIElementExt>) -> Option<Rc<dyn UIElementExt>> {
    window_trackers(elem)
        .iter()
        .find_map(|tracker| tracker.focused())
}

/// Lets the host holding the window's Core focus take platform focus back after a pointer press in
/// the host presenting the tree rooted at `root` took it without moving Core focus (a press on
/// nothing focusable). Does nothing when focus is in the pressed host itself, or nowhere. Focus on
/// an element hidden since is released first, so keys never go to a hidden host.
pub fn reclaim_keys_after_press(root: &Rc<dyn UIElementExt>) {
    release_unreachable_in_window(root);
    let Some(focused) = window_focus(root) else {
        return;
    };
    let focused_root = visual_root(&focused);
    if Rc::ptr_eq(&focused_root, root) {
        return;
    }
    if let Some(host) = focus_host(&focused_root) {
        host.reclaim_keys(&focused);
    }
}

/// Notices focus given to an element of a window while a host moves platform focus, during which
/// focus handlers run and may move focus on. Focus that leaves an element and comes back to it
/// counts, which comparing the focused elements would miss.
pub struct FocusWatch {
    target: Rc<dyn UIElementExt>,
    before: Option<u64>,
}

impl FocusWatch {
    /// Starts watching the window `target` is in.
    pub fn new(target: &Rc<dyn UIElementExt>) -> Self {
        Self {
            target: Rc::clone(target),
            before: Self::current(target).map(|(_, gained)| gained),
        }
    }

    /// The window's focused element, if it got focus after this watch started.
    pub fn moved(&self) -> Option<Rc<dyn UIElementExt>> {
        Self::current(&self.target)
            .filter(|(_, gained)| self.before != Some(*gained))
            .map(|(focused, _)| focused)
    }

    fn current(target: &Rc<dyn UIElementExt>) -> Option<(Rc<dyn UIElementExt>, u64)> {
        window_trackers(target)
            .iter()
            .find_map(|tracker| Some((tracker.focused()?, tracker.gained.get())))
    }
}

thread_local! {
    /// The number given to the last focus gain, in any window.
    static LAST_GAIN: Cell<u64> = const { Cell::new(0) };
}

/// Clears the focus of every element of the window `root` is in that has become unreachable; see
/// `FocusTracker::release_unreachable`.
pub(crate) fn release_unreachable_in_window(root: &Rc<dyn UIElementExt>) {
    for tracker in window_trackers(root) {
        tracker.release_unreachable();
    }
}

/// The element `Tab` moves on from while `focused` has focus: the outermost ancestor whose
/// descendants the tab order leaves out, or `focused` itself.
fn tab_origin(focused: Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
    let mut origin = Rc::clone(&focused);
    let mut current = focused_container(&focused);
    while let Some(node) = current {
        if node.as_ui_element().skips_descendant_tab_stops.get() {
            origin = Rc::clone(&node);
        }
        current = focused_container(&node);
    }
    origin
}

/// The Visual parent of `elem`, or the control hosting its tree when `elem` is a nested root.
fn focused_container(elem: &Rc<dyn UIElementExt>) -> Option<Rc<dyn UIElementExt>> {
    elem.visual_parent().or_else(|| hosting_owner(elem))
}

/// Whether `elem` and every visual ancestor participate in layout (none is
/// `Visibility::Collapsed` or exiting), up through the owners of nested hosts, all of them active.
fn is_reachable(elem: &Rc<dyn UIElementExt>) -> bool {
    let mut current = Some(Rc::clone(elem));
    while let Some(node) = current {
        if !node.participates_in_layout() {
            return false;
        }
        current = match node.visual_parent() {
            Some(parent) => Some(parent),
            None => match hosting_owner(&node) {
                Some(_) if !is_active_root(&node) => return false,
                owner => owner,
            },
        };
    }
    true
}

/// Moves focus out of a nested host that stops being presented: to the control owning it, or
/// nowhere when that control cannot take focus or no longer owns `root`. The focused element may be
/// in a host nested further in, such as a `ScrollView` in a `TabView` page. Backends call it once
/// `FocusHost::is_active` reports `false`, before releasing the host's native views. Runs focus
/// handlers. Returns `false`, doing nothing, when nothing in there has focus.
pub fn release_deactivated_host(root: &Rc<dyn UIElementExt>) -> bool {
    let held = trackers_from(root)
        .into_iter()
        .find_map(|tracker| tracker.focused().map(|focused| (tracker, focused)));
    let Some((tracker, focused)) = held else {
        return false;
    };
    if let Some(owner) = hosting_owner(root) {
        crate::ui::request_focus(&owner);
    }
    // The request may have been refused, or a handler may have moved focus elsewhere.
    if tracker
        .focused()
        .is_some_and(|current| Rc::ptr_eq(&current, &focused))
    {
        tracker.clear_focus();
    }
    true
}

/// `target`'s bounds in the coordinates of its own hosted tree's root, transforms applied.
pub fn focus_bounds(target: &Rc<dyn UIElementExt>) -> Rect {
    crate::accessibility::bounds_in_root(target)
}

/// How far a scroll viewport has to move so that `target` is entirely visible: the smallest
/// movement, zero when it already is. A target larger than the viewport is aligned to its leading
/// (top or left) edge. Both rectangles are in the scrolled content's coordinates, and an axis that
/// does not scroll is never moved.
pub fn reveal_offset(viewport: Rect, target: Rect, horizontal: bool, vertical: bool) -> Point {
    fn axis(view_start: f32, view_length: f32, start: f32, length: f32) -> f32 {
        if start < view_start || length > view_length {
            start - view_start
        } else {
            (start + length - view_start - view_length).max(0.0)
        }
    }
    Point {
        x: if horizontal {
            axis(viewport.x, viewport.width, target.x, target.width)
        } else {
            0.0
        },
        y: if vertical {
            axis(viewport.y, viewport.height, target.y, target.height)
        } else {
            0.0
        },
    }
}

/// The part of `target` inside `viewport`, for scrolling the viewports further out. A target that
/// is outside becomes an empty rectangle on the nearest edge, so they still scroll towards it.
pub fn visible_part(viewport: Rect, target: Rect) -> Rect {
    fn axis(view_start: f32, view_length: f32, start: f32, length: f32) -> (f32, f32) {
        let view_end = view_start + view_length.max(0.0);
        let from = start.clamp(view_start, view_end);
        (from, (start + length).clamp(from, view_end) - from)
    }
    let (x, width) = axis(viewport.x, viewport.width, target.x, target.width);
    let (y, height) = axis(viewport.y, viewport.height, target.y, target.height);
    Rect {
        x,
        y,
        width,
        height,
    }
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
    /// Which focus gain gave `focused` its focus; see `FocusWatch`.
    gained: Cell<u64>,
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

    /// Moves focus to `target`, an element of this tracker's host. Returns `false` (and does
    /// nothing) if `target` cannot take focus (`Self::can_focus`) — matching WinUI3's
    /// `Control.Focus` returning `false` for a non-focusable control. On success, fires
    /// `on_lost_focus` (non-bubbling, `dispatch_direct`) at the previously-focused element (if any)
    /// with its own `focus_state` reset to `Unfocused` first, then `on_got_focus` at `target` with
    /// its `focus_state` set to `state` first — matching real `GotFocus`/`LostFocus`, where the
    /// property is already updated by the time the handler observes it. A no-op (returns `true`) if
    /// `target` is already the focused element.
    ///
    /// At most one element of a window has focus, nested hosts included: the other hosts' focus is
    /// released first. If an `on_lost_focus` handler gives focus to another element, that newer
    /// request wins and this one returns `false`.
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
        // Recorded before any handler runs, so focus a handler sets is not taken for old focus.
        let others: Vec<_> = window_trackers(target)
            .into_iter()
            .filter(|tracker| !std::ptr::eq(Rc::as_ptr(tracker), self))
            .filter_map(|tracker| tracker.focused().map(|focused| (tracker, focused)))
            .collect();
        let released = self.focused.borrow().is_some() || !others.is_empty();
        self.clear_focus();
        for (tracker, focused) in others {
            if tracker
                .focused()
                .is_some_and(|current| Rc::ptr_eq(&current, &focused))
            {
                tracker.clear_focus();
            }
        }
        if released {
            if let Some(newer) = self.focused().or_else(|| window_focus(target)) {
                return Rc::ptr_eq(&newer, target);
            }
        }
        target.set_focus_state(state);
        *self.focused.borrow_mut() = Some(Rc::clone(target));
        self.gained.set(LAST_GAIN.get() + 1);
        LAST_GAIN.set(self.gained.get());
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

    /// The innermost pushed focus trap, if any.
    fn trap(&self) -> Option<Rc<dyn UIElementExt>> {
        self.trap_stack.borrow().last().cloned()
    }

    /// The element whose subtree `Tab` cycles through when it arrives in the tree rooted at `root`:
    /// the first focus trap on the way out through the hosting owners, or the window's root.
    fn traversal_scope(&self, root: &Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
        if let Some(trap) = self.trap() {
            return trap;
        }
        let mut scope = Rc::clone(root);
        while let Some(owner) = hosting_owner(&scope) {
            scope = visual_root(&owner);
            let trap = focus_host(&scope)
                .and_then(|host| host.focus_tracker())
                .and_then(|tracker| tracker.trap());
            if let Some(trap) = trap {
                return trap;
            }
        }
        scope
    }

    /// Computes `tab_order()` over the current trap scope (if any) or the whole window `root` (the
    /// tree of this tracker's host) is in, and moves focus to the next/previous entry relative to
    /// the window's focused element — wrapping around at either end. If nothing is focused, starts
    /// at the edge of `root`'s own place in that order: a window's root moves to the first
    /// (`Next`) or last (`Previous`) tab stop. The target may be in another host; that host then
    /// makes platform focus follow (`FocusHost::follow_keyboard_focus`). `Up`/`Down`/`Left`/`Right`
    /// are not yet implemented (see `FocusDirection`'s own doc comment) and always return `false`.
    /// Always focuses with `FocusState::Keyboard`. Returns `false` if there is no tab stop to move
    /// to.
    pub fn move_focus(&self, root: &Rc<dyn UIElementExt>, direction: FocusDirection) -> bool {
        let forward = match direction {
            FocusDirection::Next => true,
            FocusDirection::Previous => false,
            FocusDirection::Up
            | FocusDirection::Down
            | FocusDirection::Left
            | FocusDirection::Right => return false,
        };
        let TabOrder {
            stops,
            key_host_start,
        } = tab_order(&self.traversal_scope(root), root);
        if stops.is_empty() {
            return false;
        }
        let focused = self.focused().or_else(|| window_focus(root));
        let origin = focused.clone().map(tab_origin);
        let index = origin
            .as_ref()
            .and_then(|origin| stops.iter().position(|stop| Rc::ptr_eq(stop, origin)));
        let count = stops.len();
        let next = match index {
            // `Shift+Tab` from inside an element that leaves out its descendants goes to the
            // element itself, which precedes its content.
            Some(index)
                if !forward
                    && focused
                        .as_ref()
                        .is_some_and(|focused| !Rc::ptr_eq(focused, &stops[index])) =>
            {
                index
            }
            Some(index) if forward => (index + 1) % count,
            Some(index) => (index + count - 1) % count,
            None if forward => key_host_start % count,
            None => (key_host_start + count - 1) % count,
        };
        self.focus_by_keyboard(&stops[next])
    }

    /// Focuses `target` through the tracker of the host it is in, then lets that host follow.
    fn focus_by_keyboard(&self, target: &Rc<dyn UIElementExt>) -> bool {
        let host = focus_host(&visual_root(target));
        let tracker = host.as_ref().and_then(|host| host.focus_tracker());
        let tracker = tracker.as_deref().unwrap_or(self);
        if !tracker.set_focus(target, FocusState::Keyboard) {
            return false;
        }
        // A focus handler may have moved focus on; that request already moved platform focus.
        let still_focused = tracker
            .focused()
            .is_some_and(|focused| Rc::ptr_eq(&focused, target));
        if let Some(host) = host.filter(|_| still_focused) {
            host.follow_keyboard_focus(target);
        }
        true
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

    /// A host as a backend registers it: its own tracker, an active flag, and a record of the
    /// elements it was asked to follow.
    struct TestHost {
        tracker: Rc<FocusTracker>,
        active: std::cell::Cell<bool>,
        followed: RefCell<Vec<Rc<dyn UIElementExt>>>,
        reclaimed: RefCell<Vec<Rc<dyn UIElementExt>>>,
    }

    impl FocusHost for TestHost {
        fn request_focus(&self, target: &Rc<dyn UIElementExt>) -> bool {
            self.tracker.set_focus(target, FocusState::Programmatic)
        }
        fn clear_focus_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool {
            self.tracker.clear_focus_in_subtree(subtree)
        }
        fn is_active(&self) -> bool {
            self.active.get()
        }
        fn focus_tracker(&self) -> Option<Rc<FocusTracker>> {
            Some(Rc::clone(&self.tracker))
        }
        fn follow_keyboard_focus(&self, target: &Rc<dyn UIElementExt>) {
            self.followed.borrow_mut().push(Rc::clone(target));
        }
        fn reclaim_keys(&self, target: &Rc<dyn UIElementExt>) {
            self.reclaimed.borrow_mut().push(Rc::clone(target));
        }
    }

    type Element = Rc<VerticalLayout>;

    fn as_dyn(element: &Element) -> Rc<dyn UIElementExt> {
        element.clone()
    }

    fn host(root: &Element) -> Rc<TestHost> {
        let host = Rc::new(TestHost {
            tracker: Rc::new(FocusTracker::new()),
            active: std::cell::Cell::new(true),
            followed: RefCell::new(Vec::new()),
            reclaimed: RefCell::new(Vec::new()),
        });
        root.set_focus_host(Some(host.clone()));
        host
    }

    fn container(children: &[&Element]) -> Element {
        let node = VerticalLayout::new();
        for child in children {
            node.children().add((*child).clone());
        }
        node
    }

    /// `before, owner (a tab stop, like TabView) -> page [p1, p2], after`.
    struct Nested {
        before: Element,
        owner: Element,
        after: Element,
        root: Element,
        root_host: Rc<TestHost>,
        p1: Element,
        p2: Element,
        page: Element,
        page_host: Rc<TestHost>,
    }

    fn nested() -> Nested {
        let (before, owner, after) = (tab_stop(), tab_stop(), tab_stop());
        let root = container(&[&before, &owner, &after]);
        let (p1, p2) = (tab_stop(), tab_stop());
        let page = container(&[&p1, &p2]);
        crate::ui::link_hosted_content(&as_dyn(&page), &as_dyn(&owner));
        Nested {
            root_host: host(&root),
            page_host: host(&page),
            before,
            owner,
            after,
            root,
            p1,
            p2,
            page,
        }
    }

    /// The window's focused element, asserting there is at most one and that every element's
    /// `focus_state` agrees.
    fn focused_in(root: &Element) -> Option<Rc<dyn UIElementExt>> {
        let focused: Vec<_> = window_trackers(&as_dyn(root))
            .iter()
            .filter_map(|tracker| tracker.focused())
            .collect();
        assert!(focused.len() <= 1, "one focused element per window");
        focused.into_iter().next()
    }

    /// Presses Tab in the host that has focus (`root` when none has), as a backend does.
    fn press(root: &Element, direction: FocusDirection) {
        let key_root = focused_in(root).map_or_else(|| as_dyn(root), |f| visual_root(&f));
        let tracker = focus_host(&key_root).unwrap().focus_tracker().unwrap();
        assert!(tracker.move_focus(&key_root, direction));
    }

    fn assert_cycle(root: &Element, direction: FocusDirection, expected: &[&Element]) {
        for (step, stop) in expected.iter().enumerate() {
            press(root, direction);
            let focused = focused_in(root).expect("focused");
            assert!(
                Rc::ptr_eq(&focused, &as_dyn(stop)),
                "step {step} of {direction:?}"
            );
            assert_eq!(focused.focus_state(), FocusState::Keyboard);
        }
    }

    #[test]
    fn tab_cycles_through_nested_content_after_its_owner() {
        let n = nested();
        let forward = [&n.before, &n.owner, &n.p1, &n.p2, &n.after, &n.before];
        assert_cycle(&n.root, FocusDirection::Next, &forward);
        let backward = [&n.after, &n.p2, &n.p1, &n.owner, &n.before];
        assert_cycle(&n.root, FocusDirection::Previous, &backward);
        // Every target was followed by its own host only.
        assert_eq!(n.page_host.followed.borrow().len(), 4);
        assert_eq!(n.root_host.followed.borrow().len(), 7);
    }

    #[test]
    fn nested_content_of_a_non_tab_stop_owner_and_nested_in_nested_content() {
        let n = nested();
        // A ScrollView (not a tab stop) inside the page, between p1 and p2.
        let scroll = VerticalLayout::new();
        n.page.children().insert(1, scroll.clone());
        let inner = tab_stop();
        let content = container(&[&inner]);
        let _content_host = host(&content);
        crate::ui::link_hosted_content(&as_dyn(&content), &as_dyn(&scroll));
        let forward = [
            &n.before, &n.owner, &n.p1, &inner, &n.p2, &n.after, &n.before,
        ];
        assert_cycle(&n.root, FocusDirection::Next, &forward);
        let backward = [&n.after, &n.p2, &inner, &n.p1, &n.owner, &n.before];
        assert_cycle(&n.root, FocusDirection::Previous, &backward);
    }

    #[test]
    fn focus_order_is_compared_within_one_host() {
        let n = nested();
        n.p2.set_focus_order(Some(-5));
        let inner_reordered = [&n.before, &n.owner, &n.p2, &n.p1, &n.after];
        assert_cycle(&n.root, FocusDirection::Next, &inner_reordered);
        n.root_host.tracker.clear_focus();
        n.owner.set_focus_order(Some(0));
        let block_moved = [&n.owner, &n.p2, &n.p1, &n.before, &n.after];
        assert_cycle(&n.root, FocusDirection::Next, &block_moved);
    }

    #[test]
    fn inactive_collapsed_and_skipped_nested_content_is_left_out() {
        use crate::layout::Visibility;

        let outer = |n: &Nested| [n.before.clone(), n.owner.clone(), n.after.clone()];
        let n = nested();
        n.page_host.active.set(false);
        let stops = outer(&n);
        assert_cycle(
            &n.root,
            FocusDirection::Next,
            &stops.iter().collect::<Vec<_>>(),
        );
        assert!(!n.p1.focus(), "an element of an inactive page is refused");

        let n = nested();
        n.owner.as_ui_element().skips_descendant_tab_stops.set(true);
        assert!(n.p1.focus(), "still focusable from code");
        assert_cycle(&n.root, FocusDirection::Next, &[&n.after]);
        assert!(n.p1.focus());
        assert_cycle(&n.root, FocusDirection::Previous, &[&n.owner, &n.before]);

        let n = nested();
        n.owner
            .as_ui_element()
            .set_visibility(Visibility::Collapsed);
        assert!(!n.p1.focus(), "content of a collapsed owner is refused");
        assert_cycle(&n.root, FocusDirection::Next, &[&n.before, &n.after]);
    }

    #[test]
    fn empty_nested_content_is_passed_over() {
        let n = nested();
        n.p1.set_tab_stop(false);
        n.p2.set_tab_stop(false);
        assert_cycle(
            &n.root,
            FocusDirection::Next,
            &[&n.before, &n.owner, &n.after],
        );
        assert_cycle(&n.root, FocusDirection::Previous, &[&n.owner, &n.before]);
    }

    #[test]
    fn tab_without_focus_starts_where_the_key_arrived() {
        let page = |n: &Nested| as_dyn(&n.page);
        let n = nested();
        n.page_host
            .tracker
            .move_focus(&page(&n), FocusDirection::Next);
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.p1)));
        let n = nested();
        n.page_host
            .tracker
            .move_focus(&page(&n), FocusDirection::Previous);
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.owner)));
        // The key arrived outside while an element inside has focus: that element is the origin.
        let n = nested();
        assert!(n.p1.focus());
        n.root_host
            .tracker
            .move_focus(&as_dyn(&n.root), FocusDirection::Next);
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.p2)));
    }

    #[test]
    fn a_focus_trap_limits_traversal_from_nested_content() {
        let n = nested();
        n.root_host.tracker.push_trap(as_dyn(&n.owner));
        assert!(n.p2.focus());
        assert_cycle(&n.root, FocusDirection::Next, &[&n.owner, &n.p1, &n.p2]);
        n.root_host.tracker.pop_trap();
        assert_cycle(&n.root, FocusDirection::Next, &[&n.after]);
    }

    fn log_focus(name: &'static str, element: &Element, log: &Rc<RefCell<Vec<String>>>) {
        for event in ["on_lost_focus", "on_got_focus"] {
            let log = log.clone();
            element.register_routed_handler::<()>(
                event,
                Box::new(move |_, _| log.borrow_mut().push(format!("{name} {event}"))),
            );
        }
    }

    #[test]
    fn moving_between_hosts_loses_then_gains_once() {
        let n = nested();
        let log = Rc::new(RefCell::new(Vec::new()));
        log_focus("before", &n.before, &log);
        log_focus("p1", &n.p1, &log);
        assert!(n.before.focus());
        assert!(n.p1.focus());
        assert!(n.before.focus());
        // A pointer press goes through `set_focus` of the pressed host's own tracker.
        let p1 = as_dyn(&n.p1);
        assert!(n.page_host.tracker.set_focus(&p1, FocusState::Pointer));
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &p1));
        assert_eq!(n.before.focus_state(), FocusState::Unfocused);
        let (gain_before, gain_p1) = (
            ["p1 on_lost_focus", "before on_got_focus"],
            ["before on_lost_focus", "p1 on_got_focus"],
        );
        let expected = [
            &["before on_got_focus"][..],
            &gain_p1,
            &gain_before,
            &gain_p1,
        ]
        .concat();
        assert_eq!(*log.borrow(), expected);
    }

    #[test]
    fn focus_requested_by_a_lost_focus_handler_wins() {
        let n = nested();
        let p2 = n.p2.clone();
        n.before.register_routed_handler::<()>(
            "on_lost_focus",
            Box::new(move |_, _| {
                p2.focus();
            }),
        );
        assert!(n.before.focus());
        assert!(!n.after.focus(), "the newer request wins");
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.p2)));
        assert_eq!(n.after.focus_state(), FocusState::Unfocused);
        // A keyboard move that loses the same way is not followed by its host either.
        assert!(n.before.focus());
        let root = as_dyn(&n.root);
        assert!(!n.root_host.tracker.move_focus(&root, FocusDirection::Next));
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.p2)));
        assert!(n.root_host.followed.borrow().is_empty());
    }

    #[test]
    fn deactivating_the_focused_host_moves_focus_to_its_owner() {
        let n = nested();
        let page = as_dyn(&n.page);
        assert!(n.p1.focus());
        n.page_host.active.set(false);
        release_deactivated_host(&page);
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.owner)));
        assert_eq!(n.owner.focus_state(), FocusState::Programmatic);

        // An owner that cannot take focus: focus is only released.
        n.page_host.active.set(true);
        assert!(n.p1.focus());
        n.owner.set_tab_stop(false);
        n.page_host.active.set(false);
        release_deactivated_host(&page);
        assert!(focused_in(&n.root).is_none());

        // Focus elsewhere is untouched.
        assert!(n.after.focus());
        release_deactivated_host(&page);
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.after)));
    }

    /// `nested()` with a scroll area in its page, whose content `[inner]` is a further nested host.
    /// The content comes last: links are weak, so the caller keeps it alive as a peer would.
    fn doubly_nested() -> (Nested, Element, Element, Element) {
        let n = nested();
        let (scroll, inner) = (container(&[]), tab_stop());
        n.page.children().add(scroll.clone());
        let content = container(&[&inner]);
        crate::ui::link_hosted_content(&as_dyn(&content), &as_dyn(&scroll));
        host(&content);
        (n, scroll, inner, content)
    }

    #[test]
    fn deactivating_a_host_releases_focus_nested_further_in() {
        let (n, _scroll, inner, _content) = doubly_nested();
        let page = as_dyn(&n.page);
        assert!(inner.focus());
        n.page_host.active.set(false);
        assert!(release_deactivated_host(&page));
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.owner)));
        assert_eq!(inner.focus_state(), FocusState::Unfocused);
        press(&n.root, FocusDirection::Next);
        assert!(Rc::ptr_eq(&focused_in(&n.root).unwrap(), &as_dyn(&n.after)));

        // A removed page no longer has an owner: focus is only released.
        n.page_host.active.set(true);
        assert!(inner.focus());
        crate::ui::unlink_hosted_content(&page, &as_dyn(&n.owner));
        n.page_host.active.set(false);
        assert!(release_deactivated_host(&page));
        assert_eq!(inner.focus_state(), FocusState::Unfocused);
        assert!(!release_deactivated_host(&page), "nothing left to release");
    }

    #[test]
    fn collapsing_or_releasing_an_owner_clears_focus_in_its_content() {
        use crate::layout::Visibility;

        let (n, scroll, inner, _content) = doubly_nested();
        assert!(inner.focus());
        scroll.as_ui_element().set_visibility(Visibility::Collapsed);
        // The next key arrives at another host of the window.
        release_unreachable_in_window(&as_dyn(&n.root));
        assert!(focused_in(&n.root).is_none());
        assert_eq!(inner.focus_state(), FocusState::Unfocused);

        scroll.as_ui_element().set_visibility(Visibility::Visible);
        assert!(inner.focus());
        crate::ui::release_input_in_subtree(&as_dyn(&n.owner));
        assert_eq!(inner.focus_state(), FocusState::Unfocused);

        // Removed from the tree without an exit transition.
        assert!(inner.focus());
        let lost = Rc::new(Cell::new(0));
        let count = Rc::clone(&lost);
        inner.register_routed_handler::<()>(
            "on_lost_focus",
            Box::new(move |_, _| count.set(count.get() + 1)),
        );
        crate::ui::unmount_region_subtree(&as_dyn(&scroll));
        assert_eq!(inner.focus_state(), FocusState::Unfocused);
        assert_eq!(lost.get(), 1);
    }

    #[test]
    fn a_press_in_another_host_lets_the_focused_host_reclaim_keys() {
        let n = nested();
        let (root, page) = (as_dyn(&n.root), as_dyn(&n.page));
        reclaim_keys_after_press(&root);
        assert!(n.p1.focus());
        reclaim_keys_after_press(&page);
        assert!(n.page_host.reclaimed.borrow().is_empty());
        reclaim_keys_after_press(&root);
        assert!(Rc::ptr_eq(
            &n.page_host.reclaimed.borrow()[0],
            &as_dyn(&n.p1)
        ));
        assert!(n.root_host.reclaimed.borrow().is_empty());

        // The owner was collapsed since, and no key has released the focus yet.
        n.owner
            .as_ui_element()
            .set_visibility(crate::layout::Visibility::Collapsed);
        reclaim_keys_after_press(&root);
        assert_eq!(n.page_host.reclaimed.borrow().len(), 1);
        assert_eq!(n.p1.focus_state(), FocusState::Unfocused);
    }

    #[test]
    fn focus_watch_sees_focus_come_back_to_the_same_element() {
        let n = nested();
        assert!(n.p1.focus());
        let watch = FocusWatch::new(&as_dyn(&n.after));
        assert!(watch.moved().is_none());
        assert!(n.p1.focus(), "already focused");
        assert!(watch.moved().is_none(), "not a new gain");
        n.page_host.tracker.clear_focus();
        assert!(watch.moved().is_none());
        assert!(n.p1.focus());
        assert!(Rc::ptr_eq(&watch.moved().unwrap(), &as_dyn(&n.p1)));
    }

    #[test]
    fn visible_part_of_an_outside_target_is_the_nearest_edge() {
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        let viewport = rect(10.0, 100.0, 50.0, 80.0);
        assert_eq!(
            visible_part(viewport, rect(0.0, 90.0, 30.0, 40.0)),
            rect(10.0, 100.0, 20.0, 30.0)
        );
        assert_eq!(
            visible_part(viewport, rect(200.0, 120.0, 30.0, 40.0)),
            rect(60.0, 120.0, 0.0, 40.0)
        );
        assert_eq!(
            visible_part(viewport, rect(20.0, 0.0, 10.0, 20.0)),
            rect(20.0, 100.0, 10.0, 0.0)
        );
    }

    #[test]
    fn relinking_and_unlinking_hosted_content() {
        use crate::ui::{link_hosted_content, unlink_hosted_content};

        let n = nested();
        let page = as_dyn(&n.page);
        // Registering again does not duplicate the block.
        link_hosted_content(&page, &as_dyn(&n.owner));
        assert_eq!(hosted_content(&as_dyn(&n.owner)).len(), 1);
        // Another owner adopts it; the previous owner's late unlink changes nothing.
        link_hosted_content(&page, &as_dyn(&n.before));
        unlink_hosted_content(&page, &as_dyn(&n.owner));
        assert_cycle(
            &n.root,
            FocusDirection::Next,
            &[&n.before, &n.p1, &n.p2, &n.owner, &n.after],
        );
        unlink_hosted_content(&page, &as_dyn(&n.before));
        assert!(hosting_owner(&page).is_none());
        assert_cycle(
            &n.root,
            FocusDirection::Next,
            &[&n.before, &n.owner, &n.after],
        );
        // Both directions are weak.
        link_hosted_content(&page, &as_dyn(&n.owner));
        let (owner, weak_page) = (n.owner.clone(), Rc::downgrade(&page));
        drop((n, page));
        assert!(weak_page.upgrade().is_none());
        assert!(hosted_content(&as_dyn(&owner)).is_empty());
    }

    #[test]
    fn reveal_offset_is_the_smallest_movement() {
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        let view = rect(0.0, 100.0, 50.0, 100.0);
        let offset = |target, horizontal, vertical| {
            let point = reveal_offset(view, target, horizontal, vertical);
            (point.x, point.y)
        };
        assert_eq!(offset(rect(0.0, 120.0, 10.0, 80.0), true, true), (0.0, 0.0));
        assert_eq!(
            offset(rect(0.0, 90.0, 10.0, 20.0), true, true),
            (0.0, -10.0)
        );
        assert_eq!(
            offset(rect(0.0, 190.0, 10.0, 20.0), true, true),
            (0.0, 10.0)
        );
        // Larger than the viewport: the leading edge.
        assert_eq!(
            offset(rect(0.0, 150.0, 10.0, 300.0), true, true),
            (0.0, 50.0)
        );
        // Only scrolling axes move.
        assert_eq!(
            offset(rect(60.0, 300.0, 10.0, 10.0), false, true),
            (0.0, 110.0)
        );
        assert_eq!(
            offset(rect(60.0, 300.0, 10.0, 10.0), true, false),
            (20.0, 0.0)
        );
    }
}
