//! The tree host: one `NSView` subclass that reflects an `elwindui_core` element tree into real
//! `NSView` subviews and `CALayer` sublayers, and feeds native events back into core's
//! pointer/keyboard/focus dispatchers.
//!
//! `InnerWindow`'s content view and `InnerTabView`'s per-tab content area are each one of these.
//! Depends downward on `render` for all drawing; `replay` below is the pass that consumes this
//! view's own layer caches, which is why it lives here rather than under `render`.

use crate::ffi::{AnyView, mtm};
use elwindui_core::base::{Point, Rect};
use elwindui_core::input::{
    FocusState, Key, KeyModifiers, KeyboardDispatcher, MouseButton, PointerDispatcher, RawKeyEvent,
    RawKeyEventKind, RawPointerEvent, RawPointerEventKind, RawTextInputEvent,
};
use elwindui_core::ui::popup::PopupSurfaceHandle;
use elwindui_core::ui::{
    AnimationFrameHost, AnimationRuntime, ContextMenuPresentation, ContextMenuService,
    ContextRequest, CoordinateHost, FocusHost, InvalidationKind, PointerGestureHost, RelayoutHost,
    ResolvedContextDefinition, UIElementExt, layout_root,
};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibilityGroupRole, NSAccessibilityLayoutChangedNotification,
    NSAccessibilityPostNotification, NSApplicationDidResignActiveNotification, NSEvent, NSMenu,
    NSScreen, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow,
    NSWindowDidResignKeyNotification,
};
use objc2_core_video::{CVDisplayLink, CVOptionFlags, CVReturn, CVTimeStamp};
use objc2_foundation::{
    NSArray, NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

mod accessibility;
mod event;
pub(crate) mod replay;

use accessibility::AppKitAccessibilityHost;
use event::*;
use replay::*;

/// How often one `relayout` measures again for native sizes that turned out to be provisional
/// (Issue #393). One is enough for a control that settles; the others cover a size that changes
/// again meanwhile.
const MAX_NATIVE_CORRECTION_PASSES: usize = 3;

thread_local! {
    /// Stack of `NSWindow` pointers currently undergoing a synchronous same-window backdrop
    /// reparent transaction (`inner::backdrop::SurfaceBackdropController::apply`, Issue #405).
    ///
    /// Scoped to the exact `NSWindow` pointer and popped by an RAII guard so every `TreeHost` in
    /// that window's subtree — including nested hosts inside `InnerTabView` and `InnerScrollView` —
    /// ignores only the transient `viewWillMoveToWindow(nil)` / `viewWillMoveToWindow(same_window)`
    /// pair while real window moves, detaches, and closes continue to cancel gestures and snapshot
    /// leaving native views unchanged.
    static REPARENTING_WINDOWS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` while marking `window` as performing a same-window backdrop reparent transaction.
pub(crate) fn with_same_window_reparent<R>(window: &NSWindow, f: impl FnOnce() -> R) -> R {
    let key = window as *const NSWindow as usize;
    REPARENTING_WINDOWS.with(|stack| stack.borrow_mut().push(key));
    struct PopGuard(usize);
    impl Drop for PopGuard {
        fn drop(&mut self) {
            REPARENTING_WINDOWS.with(|stack| {
                let mut stack = stack.borrow_mut();
                if let Some(pos) = stack.iter().rposition(|&entry| entry == self.0) {
                    stack.remove(pos);
                }
            });
        }
    }
    let _guard = PopGuard(key);
    f()
}

/// Returns whether `window` is currently inside a synchronous same-window reparent transaction.
pub(crate) fn is_window_reparenting(window: &NSWindow) -> bool {
    let key = window as *const NSWindow as usize;
    REPARENTING_WINDOWS.with(|stack| stack.borrow().contains(&key))
}

fn is_same_window_reparent_transition(current: &NSWindow, new_window: Option<&NSWindow>) -> bool {
    is_window_reparenting(current) && new_window.is_none_or(|new| std::ptr::eq(current, new))
}

/// The single reusable "reflect an `Rc<dyn elwindui_core::ui::UIElement>` into real `NSView`
/// subviews/`CAShapeLayer`/`CATextLayer` sublayers" host — `InnerWindow`'s content view and
/// `InnerTabView`'s per-tab content area both are one of these.
pub struct TreeHostIvars {
    pub(crate) tree: RefCell<Option<Rc<dyn UIElementExt>>>,
    /// The retained core-side rendering description for the currently hosted Visual tree.
    pub(crate) render_tree: RefCell<Option<elwindui_core::graphics::RenderTree>>,
    /// Native compositor islands, keyed by `AnyView` identity. They must survive ordinary
    /// relayouts so the first responder is not detached from the view hierarchy.
    pub(crate) native_containers: RefCell<HashMap<usize, Retained<NativeIslandView>>>,
    /// `AnyView` identity -> the owning `UIElement`'s `render_group_id`
    /// (`RenderCommand::NativeControl::owner_id`) — populated/pruned in lockstep with
    /// `native_containers`. Lets `ElwinduiWindow::makeFirstResponder:` resolve "which elwindui
    /// element does this native container belong to" without a second registry of its own; see
    /// `resolve_native_owner_id`.
    pub(crate) native_owner_ids: RefCell<HashMap<usize, u64>>,
    /// `AnyView` identity -> the owning Core element. A container whose owner is still in the
    /// hosted tree but no longer rendered (it or an ancestor is collapsed) stays attached and
    /// hidden in place, like a hidden `NSView` elsewhere, instead of being removed (#350).
    pub(crate) native_owner_elements: RefCell<HashMap<usize, std::rc::Weak<dyn UIElementExt>>>,
    /// Whether the last update gave up on a native size that kept changing (Issue #393).
    pub(crate) native_measurements_unsettled: Cell<bool>,
    /// The settled native leaves of a host that is leaving its window, from
    /// `viewWillMoveToWindow:` until `viewDidMoveToWindow` (Issue #393).
    pub(crate) leaving_native_views: RefCell<Vec<AnyView>>,
    /// Stable synthetic AX objects keyed by Core semantic identity. The cache contains no native
    /// widget state; each object reads the current immutable Core snapshot on demand.
    pub(crate) accessibility_elements: RefCell<
        HashMap<
            elwindui_core::accessibility::AccessibilityId,
            Retained<accessibility::SyntheticAccessibilityElement>,
        >,
    >,
    pub(crate) accessibility_runtime: Rc<elwindui_core::accessibility::AccessibilityRuntime>,
    /// The control (native `TabView` / `ScrollView`) whose nested hosted tree this host is;
    /// `None` for a host that is not nested content (a window root, a popup). Weak only, so it
    /// never extends the control's lifetime (Issue #330).
    pub(crate) hosted_owner: RefCell<Option<std::rc::Weak<dyn UIElementExt>>>,
    /// `true` only while `AppKitFocusHost::request_focus` moves the window's first responder, so
    /// `ElwinduiWindow::makeFirstResponder:` reports that gain as `FocusState::Programmatic`
    /// rather than `Pointer` (Issue #341).
    pub(crate) programmatic_focus: Cell<bool>,
    /// Native islands whose owning Core Visual is currently not eligible for input/focus. They
    /// remain visible during an exit transition, while `hitTest:` routes their mouse events back
    /// to this host so Core's presentation-aware hit test can choose the active tree instead.
    pub(crate) suppressed_native_ids: RefCell<HashSet<usize>>,
    /// Everything a replay pass reads or writes besides the live `CALayer`/`NSView` tree itself
    /// (per-group container cache, image/vector-raster caches) — see `replay::ReplayState`'s own
    /// doc comment. Held as a single `RefCell` so a pass takes one borrow across its whole
    /// recursion instead of several small ones.
    pub(crate) replay_state: RefCell<ReplayState>,
    /// Set once, right after construction — lets `set_tree` hand out an `AppKitRelayoutHost`
    /// wrapping a weak reference back to this same view, without needing a `Retained<Self>` in
    /// hand at that point.
    pub(crate) weak_self: RefCell<objc2::rc::Weak<TreeHost>>,
    /// Turns this view's own raw `NSEvent`s into `elwindui_core::ui::hit_test`/`dispatch_routed`
    /// calls against `tree` — see `elwindui_core::input::PointerDispatcher`'s own doc comment.
    /// The current backend range recorded in `docs/status/backend_status.md`: self-drawn
    /// elements only, since a native subview (`Button`/`TextArea`/`TabView`, laid out as its own
    /// `native_containers` island) receives the OS mouse event directly via ordinary AppKit
    /// hit-testing, never reaching this view's own overrides below at all.
    pub(crate) pointer: PointerDispatcher,
    /// Turns this view's own raw key/text events into `elwindui_core::ui::dispatch_routed` calls
    /// against whichever element currently has focus, and owns the `FocusTracker`/
    /// `ShortcutRegistry` for whatever tree this view hosts — see
    /// `elwindui_core::input::KeyboardDispatcher`'s own doc comment.
    /// The current backend range recorded in `docs/status/backend_status.md` mirrors
    /// `pointer`'s own: self-drawn
    /// elements' virtual focus is real (`KeyboardDispatcher::focus` is the single source of truth),
    /// but a native leaf (`Button`/`TextArea`/`TabView`) receives real OS keyboard focus/events
    /// directly and needs its own individual wiring (see `native_ui.rs`'s `Button`/`TextArea`) —
    /// this view's own `keyDown:`/`keyUp:` overrides below never even fire while one is focused.
    pub(crate) keyboard: KeyboardDispatcher,
    /// The single `NSTrackingArea` this view keeps registered for itself, so `updateTrackingAreas`
    /// can remove the previous one before installing a freshly-sized replacement rather than
    /// accumulating a new one on every resize.
    pub(crate) tracking_area: RefCell<Option<Retained<NSTrackingArea>>>,
    /// `(width_unconstrained, height_unconstrained)` — `false`/`false` (the default, every existing
    /// host) means `relayout` measures against `self.frame()`'s own size, same as always. `true` on
    /// an axis means `relayout` measures that axis as `f32::INFINITY` instead, then grows `self`'s
    /// own frame to the resulting natural size on that axis — `InnerScrollView`'s content host uses
    /// this so its content reports/gets arranged at its true natural size, letting the enclosing
    /// `NSScrollView`'s native scroll physics do the rest, rather than being clamped to whatever
    /// viewport size happens to be available. See `set_unconstrained_axes`.
    pub(crate) unconstrained_axes: Cell<(bool, bool)>,
    /// `true` for the duration of a `relayout()` call — lets `AppKitRelayoutHost::request_relayout`
    /// detect a reentrant call (e.g. a `NativeControl`'s focus change synchronously running user
    /// code that calls `invalidate()`) and defer touching `render_tree` instead of trying to
    /// `borrow_mut()` it while `relayout()`'s own replay pass still holds it borrowed — see
    /// `pending_dirty_ids`/`needs_another_pass` and `relayout`'s own doc comment.
    pub(crate) relaying_out: Cell<bool>,
    /// Group ids `request_relayout` couldn't `mark_dirty` immediately because `relaying_out` was
    /// set — drained and applied right after the in-progress `relayout()` call finishes.
    pub(crate) pending_dirty_ids: RefCell<Vec<u64>>,
    /// Set by a reentrant `request_relayout` (alongside `pending_dirty_ids`) to tell `relayout()`
    /// it must schedule another pass once the current one finishes, since `setNeedsLayout(true)`
    /// called mid-pass is not guaranteed to still be honored once AppKit's own layout pass (which
    /// is what got this `relayout()` running in the first place) completes.
    pub(crate) needs_another_pass: Cell<bool>,
    /// A follow-up pass was requested and no update has started since.
    pub(crate) follow_up_due: Cell<bool>,
    /// The strongest `InvalidationKind` any `request_relayout` call has asked for since the last
    /// `relayout_inner` pass consumed it — `None` means no explicit request arrived (a `layout`
    /// callback can still fire for other reasons, e.g. a window resize; see `relayout_inner`'s own
    /// handling of `frame_changed`). Coalesced by `max` rather than overwritten, mirroring the
    /// WinUI3 backend's own `pending: Cell<bool>` coalescing (`WinUI3RelayoutHost`) — several
    /// `request_relayout` calls within one runloop turn collapse into a single pass at the
    /// strongest kind any of them needed.
    pub(crate) pending_invalidation: Cell<Option<InvalidationKind>>,
    /// `pending_invalidation` comes only from a native size that the last update gave up on. It
    /// waits for the next update and is no reason to run one.
    pub(crate) only_unsettled_pending: Cell<bool>,
    /// `self.frame().size` as of the last `relayout_inner` pass — compared against the current
    /// frame at the top of the next pass so a resize (which `layout` can trigger with no
    /// `request_relayout` call at all) is never treated as a `Render`-only pass.
    pub(crate) last_layout_size: Cell<objc2_foundation::NSSize>,
    /// Whether this host currently participates in layout/render at all — the AppKit-side half of
    /// `docs/design/runtime/layout_design.md`'s "container participation" (a `Visible`-vs-
    /// `Collapsed` element's own `UIElementExt::participates_in_layout()` is the *other* half, and
    /// is orthogonal to this one: neither overwrites the other). `true` for every host by default
    /// (matches every existing host's behavior — only `InnerTabView`'s non-selected-tab hosts ever
    /// set this `false`, immediately after construction). See `set_active`'s own doc comment.
    pub(crate) active: Cell<bool>,
    /// Retained handle to any currently active custom popup or context menu surface.
    pub(crate) active_popup: RefCell<Option<Rc<dyn PopupSurfaceHandle>>>,
    pub(crate) animation_runtime: Rc<AnimationRuntime>,
    pub(crate) display_link: RefCell<Option<Retained<CVDisplayLink>>>,
    pub(crate) display_link_state: Box<AppKitDisplayLinkState>,
}

/// Cross-thread display-link state. The callback never touches AppKit/Core UI state: it only
/// coalesces one main-queue wake-up and transfers a retained host pointer to that queue.
pub(crate) struct AppKitDisplayLinkState {
    pub(crate) host: AtomicUsize,
    pub(crate) frame_queued: AtomicBool,
}

unsafe extern "C-unwind" fn appkit_display_link_callback(
    _display_link: NonNull<CVDisplayLink>,
    _now: NonNull<CVTimeStamp>,
    _output_time: NonNull<CVTimeStamp>,
    _flags: CVOptionFlags,
    _flags_out: NonNull<CVOptionFlags>,
    user_info: *mut c_void,
) -> CVReturn {
    if user_info.is_null() {
        return 0;
    }
    let state = unsafe { &*(user_info.cast::<AppKitDisplayLinkState>()) };
    if state.frame_queued.swap(true, Ordering::AcqRel) {
        return 0;
    }
    let host = state.host.load(Ordering::Acquire);
    if host == 0 {
        state.frame_queued.store(false, Ordering::Release);
        return 0;
    }
    let Some(retained) = (unsafe { Retained::<TreeHost>::retain(host as *mut TreeHost) }) else {
        state.frame_queued.store(false, Ordering::Release);
        return 0;
    };
    let retained = Retained::into_raw(retained) as usize;
    dispatch2::DispatchQueue::main().exec_async(move || {
        let Some(view) = (unsafe { Retained::<TreeHost>::from_raw(retained as *mut TreeHost) })
        else {
            return;
        };
        view.ivars()
            .display_link_state
            .frame_queued
            .store(false, Ordering::Release);
        if view.ivars().animation_runtime.is_idle() {
            view.stop_animation_display_link();
        } else {
            view.setNeedsLayout(true);
        }
    });
    0
}

/// `elwindui_core::ui::RelayoutHost` for `TreeHost` — wraps a *weak* reference back to the view
/// (not the view itself) since a strong one would create a reference cycle. `request_relayout`
/// silently does nothing if the view has since been deallocated (`load()` returns `None`).
pub(crate) struct AppKitRelayoutHost(objc2::rc::Weak<TreeHost>);

impl RelayoutHost for AppKitRelayoutHost {
    fn request_relayout(&self, dirty_group_id: u64, kind: InvalidationKind) {
        let Some(view) = self.0.load() else { return };
        let previous = view.ivars().pending_invalidation.get();
        // Painting moves nothing, so it gives no reason to read an unsettled size again.
        if kind > InvalidationKind::Render {
            view.ivars().only_unsettled_pending.set(false);
        }
        view.ivars()
            .pending_invalidation
            .set(Some(previous.map_or(kind, |p| p.max(kind))));
        if view.ivars().relaying_out.get() {
            // Reentrant call from inside `relayout()`'s own replay pass (see `relaying_out`'s own
            // doc comment) — `render_tree` is already borrowed by that pass, so defer the mark
            // instead of panicking on a double `borrow_mut()`.
            view.ivars()
                .pending_dirty_ids
                .borrow_mut()
                .push(dirty_group_id);
            view.ivars().needs_another_pass.set(true);
        } else if let Some(render_tree) = view.ivars().render_tree.borrow_mut().as_mut() {
            // Every kind still marks the group dirty — `Render` especially, since re-recording
            // this group's commands is the entire point of a paint-only invalidation.
            render_tree.mark_dirty(dirty_group_id);
        }
        view.setNeedsLayout(true);
    }

    fn flush_interactive_relayout(&self) {
        let Some(view) = self.0.load() else { return };
        // `request_relayout` already deferred a follow-up for anything requested during a pass.
        if view.ivars().relaying_out.get() {
            return;
        }
        // With nothing pending the last pass still stands, so callers may flush before every read.
        // `needsLayout` cannot tell: it stays set after a flush until AppKit's own layout, which
        // still follows once per event-loop turn.
        let laid_out = view.ivars().render_tree.borrow().is_some()
            && view.ivars().last_layout_size.get() == view.frame().size;
        // Paint-only work moves nothing, so it waits for that layout too.
        let pending = view.ivars().pending_invalidation.get() > Some(InvalidationKind::Render)
            && !view.ivars().only_unsettled_pending.get();
        if laid_out && !pending {
            return;
        }
        view.relayout();
    }
}

pub(crate) struct AppKitAnimationFrameHost(objc2::rc::Weak<TreeHost>);

impl AnimationFrameHost for AppKitAnimationFrameHost {
    fn animation_runtime(&self) -> Rc<AnimationRuntime> {
        let runtime = self
            .0
            .load()
            .map(|view| Rc::clone(&view.ivars().animation_runtime))
            .unwrap_or_else(AnimationRuntime::new);
        runtime.sync_now();
        runtime
    }

    fn request_animation_frame(&self) {
        if let Some(view) = self.0.load() {
            view.start_animation_display_link();
            view.setNeedsLayout(true);
        }
    }
}

/// `elwindui_core::ui::FocusHost` for `TreeHost` — the `FocusHost` counterpart to
/// `AppKitRelayoutHost`, same weak-back-reference shape. Delegates straight to
/// `TreeHostIvars::keyboard.focus`, the single source of truth for this view's own hosted tree.
pub(crate) struct AppKitFocusHost(objc2::rc::Weak<TreeHost>);

fn core_rect(rect: NSRect) -> elwindui_core::base::Rect {
    elwindui_core::base::Rect {
        x: rect.origin.x as f32,
        y: rect.origin.y as f32,
        width: rect.size.width as f32,
        height: rect.size.height as f32,
    }
}

/// Clears `TreeHostIvars::programmatic_focus` when dropped, so the flag never outlives the
/// `makeFirstResponder:` call it marks, even on unwind.
struct ProgrammaticFocusGuard<'a>(&'a Cell<bool>);

impl<'a> ProgrammaticFocusGuard<'a> {
    fn new(flag: &'a Cell<bool>) -> Self {
        flag.set(true);
        Self(flag)
    }
}

impl Drop for ProgrammaticFocusGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl FocusHost for AppKitFocusHost {
    /// Moves Core focus and, as WinUI3's host does, synchronizes the native first responder
    /// (Issue #341): a native leaf becomes first responder itself, and a self-drawn target takes
    /// first responder back to this host from another view, so keys reach what Core focused.
    /// The native-to-Core bridge in `ElwinduiWindow::makeFirstResponder:` moves Core focus first
    /// (as `Programmatic`); the `set_focus` below is then a no-op for the same target. When AppKit
    /// refuses the native view (an `NSSlider` without keyboard navigation), Core focus still
    /// moves, as before.
    fn request_focus(&self, target: &Rc<dyn UIElementExt>) -> bool {
        let Some(view) = self.0.load() else {
            return false;
        };
        // Refuse before touching the first responder, as WinUI3's host does: a collapsed target
        // (or one under a collapsed ancestor) cannot take focus, and a refused request must leave
        // the current Core and native focus untouched (#350).
        if !elwindui_core::focus::FocusTracker::can_focus(target) {
            return false;
        }
        if let Some(moved) = view.sync_first_responder_to(target) {
            // The bridge already focused `target`, or a focus handler it ran moved focus on to
            // another element. Such a newer request wins.
            return Rc::ptr_eq(&moved, target);
        }
        view.ivars()
            .keyboard
            .focus
            .set_focus(target, FocusState::Programmatic)
    }

    fn is_active(&self) -> bool {
        self.0.load().is_some_and(|view| view.ivars().active.get())
    }

    fn focus_tracker(&self) -> Option<Rc<elwindui_core::focus::FocusTracker>> {
        Some(Rc::clone(&self.0.load()?.ivars().keyboard.focus))
    }

    /// `Tab` moved Core focus here, possibly from another host: the first responder follows
    /// (Issue #383), then the target scrolls into view (Issue #342).
    fn follow_keyboard_focus(&self, target: &Rc<dyn UIElementExt>) {
        if let Some(view) = self.0.load() {
            view.sync_first_responder_to(target);
            view.scroll_into_view(target);
        }
    }

    /// A native control that accepts first responder had it itself; the press ended that, and its
    /// loss is reported on a later turn. One that refuses gets its keys through this host.
    fn reclaim_keys(&self, target: &Rc<dyn UIElementExt>) {
        let Some(view) = self.0.load() else {
            return;
        };
        let native = view.native_view_for_owner(target.render_group_id());
        if native.is_some_and(|native| native.acceptsFirstResponder()) {
            return;
        }
        if let Some(window) = view.window() {
            let _ = window.makeFirstResponder(Some(&view));
        }
    }

    fn clear_focus_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool {
        let Some(view) = self.0.load() else {
            return false;
        };
        let Some(focused) = view.ivars().keyboard.focus.focused() else {
            return false;
        };
        let focused_owner_id = focused.render_group_id();
        let mut current = Some(focused);
        while let Some(element) = current {
            if Rc::ptr_eq(&element, subtree) {
                // A native control has two focus owners: Core's logical FocusTracker and
                // AppKit's window first responder. Exit transitions can reach `finish_exit` from
                // the animation tick before the next render pass has projected
                // `input_enabled = false`, so clearing only the former can leave an NSTextField
                // first responder while its Visual is being unmounted. Resign the native
                // responder first; `makeFirstResponder:` may synchronously bridge back into
                // `FocusTracker`, so the explicit clear below remains idempotent.
                view.clear_native_focus_for_owner(focused_owner_id);
                view.ivars().keyboard.focus.clear_focus();
                return true;
            }
            current = element.visual_parent();
        }
        false
    }
}

/// Pointer-cancellation bridge for one AppKit tree. The weak view reference prevents the hosted
/// root's capability registration from retaining its native owner.
pub(crate) struct AppKitPointerGestureHost(objc2::rc::Weak<TreeHost>);

impl PointerGestureHost for AppKitPointerGestureHost {
    fn cancel_pointer_gesture_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool {
        self.0
            .load()
            .is_some_and(|view| view.ivars().pointer.cancel_for_subtree(subtree))
    }
}

/// Root/screen conversion for one hosted AppKit tree. The weak reference avoids the same host/tree
/// cycle as `AppKitRelayoutHost` and `AppKitFocusHost`.
pub(crate) struct AppKitCoordinateHost(objc2::rc::Weak<TreeHost>);

impl CoordinateHost for AppKitCoordinateHost {
    fn root_to_screen(&self, point: Point) -> Option<Point> {
        self.0.load()?.root_to_screen_point(point)
    }

    fn screen_to_root(&self, point: Point) -> Option<Point> {
        self.0.load()?.screen_to_root_point(point)
    }
}

fn appkit_screen_to_core(point: NSPoint, primary_height: f64) -> Point {
    Point {
        x: point.x as f32,
        y: (primary_height - point.y) as f32,
    }
}

fn core_screen_to_appkit(point: Point, primary_height: f64) -> NSPoint {
    NSPoint::new(point.x as f64, primary_height - point.y as f64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeIslandAccessibilityState {
    Active,
    Exiting,
}

pub(crate) struct NativeIslandIvars {
    accessibility_state: Cell<NativeIslandAccessibilityState>,
}

// The AppKit-owned native containment boundary for one `NativeControl` island.
//
// This view remains attached for transform/input/rendering, but it is never a public accessibility
// element. TreeHost's synthetic Core projection is the only public AX source, including while
// the native view is retained for an exit transition.
define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = NativeIslandIvars]
    pub(crate) struct NativeIslandView;

    unsafe impl NSObjectProtocol for NativeIslandView {}

    impl NativeIslandView {
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            false
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            Some(NSArray::from_slice(&[]))
        }

        #[unsafe(method_id(accessibilityVisibleChildren))]
        fn accessibility_visible_children(&self) -> Option<Retained<NSArray>> {
            Some(NSArray::from_slice(&[]))
        }

        #[unsafe(method_id(accessibilityChildrenInNavigationOrder))]
        fn accessibility_children_in_navigation_order(&self) -> Option<Retained<NSArray>> {
            Some(NSArray::from_slice(&[]))
        }

        #[unsafe(method_id(accessibilityHitTest:))]
        fn accessibility_hit_test(&self, point: NSPoint) -> Option<Retained<AnyObject>> {
            let _ = point;
            None
        }
    }
);

impl NativeIslandView {
    fn set_accessibility_state(&self, state: NativeIslandAccessibilityState) {
        let previous = self.ivars().accessibility_state.replace(state);
        if previous == state {
            return;
        }
        if state == NativeIslandAccessibilityState::Exiting {
            // The getter state is already Exiting before this advisory notification reaches an
            // AX client. Correctness does not depend on the client consuming the notice.
            unsafe {
                NSAccessibilityPostNotification(
                    self as &AnyObject,
                    NSAccessibilityLayoutChangedNotification,
                );
            }
        }
    }

    pub(crate) fn new() -> Retained<Self> {
        let ivars = NativeIslandIvars {
            accessibility_state: Cell::new(NativeIslandAccessibilityState::Active),
        };
        let this = Self::alloc(mtm()).set_ivars(ivars);
        let this: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: NSRect::default()] };
        // Keep the native island attached for rendering and input only. Core's synthetic host
        // projection owns all public AX semantics for both Active and Exiting.
        unsafe {
            let _: () = msg_send![&*this, setAccessibilityElement: false];
        }
        this
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = TreeHostIvars]
    pub struct TreeHost;

    unsafe impl NSObjectProtocol for TreeHost {}

    impl TreeHost {
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            accessibility::children_for_host(self, None)
        }

        #[unsafe(method_id(accessibilityVisibleChildren))]
        fn accessibility_visible_children(&self) -> Option<Retained<NSArray>> {
            accessibility::children_for_host(self, None)
        }

        #[unsafe(method_id(accessibilityChildrenInNavigationOrder))]
        fn accessibility_children_in_navigation_order(&self) -> Option<Retained<NSArray>> {
            accessibility::children_for_host(self, None)
        }

        #[unsafe(method_id(accessibilityHitTest:))]
        fn accessibility_hit_test(&self, point: NSPoint) -> Option<Retained<AnyObject>> {
            accessibility::hit_test_host(self, point)
        }
    }

    impl TreeHost {
        #[unsafe(method(layout))]
        fn layout(&self) {
            unsafe {
                let _: () = msg_send![super(self), layout];
            }
            self.relayout();
        }

        #[unsafe(method(intrinsicContentSize))]
        fn intrinsic_content_size(&self) -> objc2_foundation::NSSize {
            let size = self
                .ivars()
                .tree
                .borrow()
                .as_ref()
                .map(|tree| elwindui_core::ui::natural_size(&**tree))
                .unwrap_or(elwindui_core::base::Size { width: 0.0, height: 0.0 });
            objc2_foundation::NSSize::new(size.width as f64, size.height as f64)
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// An exiting native island remains in the AppKit subview tree for visual continuity, but
        /// it must not win AppKit's native hit-test. Returning the host itself lets the ordinary
        /// Core pointer path run; Core excludes `VisualParticipation::Exiting` from its target
        /// chain while still rendering the outgoing island above the replacement.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
            if hit.is_null() {
                return hit;
            }
            if self.is_suppressed_native_descendant(unsafe { &*hit }) {
                self as *const TreeHost as *mut NSView
            } else {
                hit
            }
        }

        /// Fires when this view's backing store resolution changes — most commonly a window
        /// dragged between displays with different `backingScaleFactor`s, but also the first
        /// `viewDidMoveToWindow` after construction. `backing_scale_factor` (and therefore every
        /// hand-built `CALayer` this view paints, via `render::add_sublayer_scaled`) is derived
        /// from `NSWindow.backingScaleFactor`, so it must be re-applied here rather than assumed
        /// to update on its own.
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            unsafe {
                let _: () = msg_send![super(self), viewDidChangeBackingProperties];
            }
            // Rasterized bitmaps in this cache are keyed by pixel size, not by scale — a bitmap
            // rasterized at 1x stays a 1x bitmap after the window moves to a Retina display.
            // `GroupCacheKey::scale` (see `replay::replay_group`) already forces every group's own
            // `CALayer` tree to rebuild when the scale changes; this cache needs an explicit drop
            // since nothing else invalidates it.
            self.ivars()
                .replay_state
                .borrow_mut()
                .vector_raster_cache
                .clear();
            // The next pass also compares the native controls' sizes at the new scale (Issue #393).
            self.setNeedsLayout(true);
        }

        /// Fires for this view when its effective appearance changes: the OS app mode under
        /// `appearance = System`, or a forced `NSApp.appearance` (Issue #384). Self-drawn text
        /// with no `foreground` is baked with the label color resolved per pass, so request a
        /// paint-only pass; `GroupCacheKey::default_text` then rebuilds every group once. Only
        /// marks state and schedules layout: no borrow is held and no Core code runs here.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            unsafe {
                let _: () = msg_send![super(self), viewDidChangeEffectiveAppearance];
            }
            self.request_appearance_repaint();
        }

        /// A hosted gesture cannot survive detaching from its native window or moving to a
        /// different one. Cancel before AppKit performs that ownership transition.
        #[unsafe(method(viewWillMoveToWindow:))]
        fn view_will_move_to_window(&self, new_window: Option<&NSWindow>) {
            if self.window().as_deref().is_some_and(|current| {
                !is_same_window_reparent_transition(current, new_window)
                    && new_window.is_none_or(|new| !std::ptr::eq(current, new))
            }) {
                self.ivars().pointer.cancel();
                if new_window.is_none() {
                    *self.ivars().leaving_native_views.borrow_mut() = self.settled_native_views();
                }
            }
            unsafe {
                let _: () = msg_send![super(self), viewWillMoveToWindow: new_window];
            }
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            unsafe {
                let _: () = msg_send![super(self), viewDidMoveToWindow];
            }
            for view in self.ivars().leaving_native_views.take() {
                view.remember_detached_reading();
            }
        }

        #[unsafe(method(elwinduiWindowDidResignKey:))]
        fn window_did_resign_key(&self, notification: &NSNotification) {
            let Some(notification_window) = notification.object() else {
                return;
            };
            let Some(window) = self.window() else { return };
            if Retained::as_ptr(&notification_window)
                == Retained::as_ptr(&window).cast::<AnyObject>()
            {
                self.ivars().pointer.cancel();
            }
        }

        #[unsafe(method(elwinduiApplicationDidResignActive:))]
        fn application_did_resign_active(&self, _notification: &NSNotification) {
            self.ivars().pointer.cancel();
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            unsafe {
                let _: () = msg_send![super(self), updateTrackingAreas];
            }
            if let Some(old) = self.ivars().tracking_area.borrow_mut().take() {
                self.removeTrackingArea(&old);
            }
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    NSTrackingAreaOptions::MouseEnteredAndExited
                        | NSTrackingAreaOptions::MouseMoved
                        | NSTrackingAreaOptions::ActiveInKeyWindow
                        | NSTrackingAreaOptions::InVisibleRect,
                    Some(self as &AnyObject),
                    None,
                )
            };
            self.addTrackingArea(&area);
            *self.ivars().tracking_area.borrow_mut() = Some(area);
        }

        /// `NSResponder`'s own gate on receiving `keyDown:`/`keyUp:` at all — `NSView`'s default is
        /// `false`, which is why this view never saw a single key event before this override.
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        /// AppKit normally consumes the first click on an inactive window only to activate it.
        /// ElwindUI's self-drawn controls must receive that same click so pointer gestures (most
        /// visibly dragging a mascot window) can begin without a separate activation click.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: &NSEvent) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if is_pointer_cancel_key(nsevent_key(event)) {
                self.ivars().pointer.cancel();
            }
            self.dispatch_key(event, true);
            self.dispatch_text_input(event);
            self.forward_default_button_key(event);
            self.continue_native_key_down(event);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            self.dispatch_key(event, false);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(window) = self.window() {
                let _ = window.makeFirstResponder(Some(self));
            }
            if let Some(prev) = self.ivars().active_popup.borrow_mut().take() {
                prev.close();
            }
            self.dispatch_pointer(event, RawPointerEventKind::Pressed(MouseButton::Left));
            self.return_keys_after_press();
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.dispatch_pointer(event, RawPointerEventKind::Released(MouseButton::Left));
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            if let Some(window) = self.window() {
                let _ = window.makeFirstResponder(Some(self));
            }
            self.dispatch_pointer(event, RawPointerEventKind::Pressed(MouseButton::Right));
            self.return_keys_after_press();
            let menu = self.menu_for_event_inner(event);
            if !menu.is_null() {
                let m = unsafe { Retained::retain(menu).unwrap() };
                NSMenu::popUpContextMenu_withEvent_forView(&m, event, self);
            }
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            self.dispatch_pointer(event, RawPointerEventKind::Released(MouseButton::Right));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.dispatch_pointer(event, RawPointerEventKind::Moved);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.dispatch_pointer(event, RawPointerEventKind::Moved);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, event: &NSEvent) {
            self.dispatch_pointer(event, RawPointerEventKind::Moved);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.dispatch_pointer(event, RawPointerEventKind::Moved);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, event: &NSEvent) {
            // A plain `Moved` re-hit-tests from `event`'s own (by now outside this view's bounds)
            // position, which naturally misses everything — `PointerDispatcher`'s hover diffing
            // then exits every element in the last-known hover chain on its own.
            self.dispatch_pointer(event, RawPointerEventKind::Moved);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            // The tree comes first. Only when nothing in it scrolled does the event go on to
            // `super`: AppKit's own `NSView.scrollWheel:` walks up to an *enclosing* `NSScrollView`
            // (see `InnerScrollView`'s own doc comment), so passing on a handled event would scroll
            // both a self-drawn list and the native scroll view around it.
            let scale = if event.hasPreciseScrollingDeltas() {
                1.0
            } else {
                WHEEL_LINE_PX
            };
            let handled = self.dispatch_pointer(
                event,
                RawPointerEventKind::WheelChanged {
                    delta_x: event.scrollingDeltaX() as f32 * scale,
                    delta_y: event.scrollingDeltaY() as f32 * scale,
                },
            );
            if !handled {
                unsafe {
                    let _: () = msg_send![super(self), scrollWheel: event];
                }
            }
        }

        #[unsafe(method(menuForEvent:))]
        fn menu_for_event(&self, event: &NSEvent) -> *mut NSMenu {
            self.menu_for_event_inner(event)
        }
    }
);

/// Logical pixels per line of a mouse wheel that reports line deltas
/// (`NSEvent.hasPreciseScrollingDeltas == false`).
const WHEEL_LINE_PX: f32 = 16.0;

fn is_pointer_cancel_key(key: Option<Key>) -> bool {
    key == Some(Key::Escape)
}

/// Arrows, Home/End and Page Up/Down (`keyCode`s 123..=126, 115, 119, 116, 121): the keys a
/// native control turns into commands (`moveRight:`, `scrollToBeginningOfDocument:`, ...)
/// through the window's key bindings.
fn is_native_command_key(key_code: u16) -> bool {
    matches!(key_code, 123..=126 | 115 | 119 | 116 | 121)
}

/// The Return key (`keyCode` 36) with no Shift/Control/Option/Command: the key a window's default
/// button answers to. WinUI3's default-button `KeyboardAccelerator` is the same unmodified Enter.
fn is_default_button_key(key_code: u16, modifiers: KeyModifiers) -> bool {
    key_code == 36 && modifiers == KeyModifiers::default()
}

impl Drop for TreeHost {
    fn drop(&mut self) {
        self.ivars()
            .display_link_state
            .host
            .store(0, Ordering::Release);
        self.stop_animation_display_link();
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver(self as &AnyObject);
        }
    }
}

impl TreeHost {
    fn is_suppressed_native_descendant(&self, view: &NSView) -> bool {
        let suppressed = self.ivars().suppressed_native_ids.borrow();
        let containers = self.ivars().native_containers.borrow();
        let mut current = Some(view.retain());
        while let Some(candidate) = current {
            if containers.iter().any(|(identity, container)| {
                suppressed.contains(identity)
                    && std::ptr::eq(
                        Retained::as_ptr(container).cast::<NSView>(),
                        Retained::as_ptr(&candidate),
                    )
            }) {
                return true;
            }
            if std::ptr::eq(
                Retained::as_ptr(&candidate),
                self as *const TreeHost as *const NSView,
            ) {
                break;
            }
            current = unsafe { candidate.superview() };
        }
        false
    }

    fn menu_for_event_inner(&self, event: &NSEvent) -> *mut NSMenu {
        let Some(tree) = self.ivars().tree.borrow().clone() else {
            return std::ptr::null_mut();
        };
        let location = self.convertPoint_fromView(event.locationInWindow(), None);
        let local_point = Point {
            x: location.x as f32,
            y: location.y as f32,
        };
        let (screen_anchor_pt, work_area) = self.query_screen_and_work_area(location);
        let request = ContextRequest::pointer(local_point, screen_anchor_pt);
        let Some((resolved, anchor)) =
            ContextMenuService::process_request(&tree, &self.ivars().keyboard.focus, &request)
        else {
            return std::ptr::null_mut();
        };
        if let Some(prev) = self.ivars().active_popup.borrow_mut().take() {
            prev.close();
        }
        match resolved.definition {
            ResolvedContextDefinition::Menu { menu, presentation } => match presentation {
                ContextMenuPresentation::Native => {
                    let menu_peer = elwindui_core::ui::__menu_peer_of(&*menu);
                    let appkit_menu = menu_peer
                        .as_any()
                        .downcast_ref::<crate::native_ui::menu::AppKitMenuPeer>()
                        .expect("AppKit menu peer");
                    Retained::autorelease_return(appkit_menu.ns())
                }
                ContextMenuPresentation::Custom => {
                    let host = crate::inner::AppKitPopupHost::new(self.window());
                    let handle = ContextMenuService::open_custom_menu_with_backdrop(
                        &host,
                        &*menu,
                        &anchor,
                        work_area,
                        resolved.owner.context_popup_backdrop(),
                    );
                    *self.ivars().active_popup.borrow_mut() = handle;
                    std::ptr::null_mut()
                }
            },
            ResolvedContextDefinition::Popup { template } => {
                let host = crate::inner::AppKitPopupHost::new(self.window());
                let handle = ContextMenuService::open_custom_popup(
                    &host,
                    &resolved.owner,
                    &template,
                    &anchor,
                    resolved.owner.effective_environment(),
                    work_area,
                );
                *self.ivars().active_popup.borrow_mut() = handle;
                std::ptr::null_mut()
            }
        }
    }

    fn query_screen_and_work_area(&self, location: NSPoint) -> (Point, Rect) {
        let m = mtm();
        let primary_screen = NSScreen::screens(m)
            .firstObject()
            .or_else(|| NSScreen::mainScreen(m));
        let primary_screen_height = primary_screen
            .as_ref()
            .map(|s| s.frame().size.height)
            .or_else(|| self.window().map(|w| w.frame().size.height))
            .unwrap_or_else(|| self.frame().size.height);

        let screen_pt = if let Some(w) = self.window() {
            let view_pt = self.convertPoint_toView(location, None);
            w.convertPointToScreen(view_pt)
        } else {
            location
        };

        let core_screen_pt = self
            .root_to_screen_point(Point {
                x: location.x as f32,
                y: location.y as f32,
            })
            .unwrap_or_else(|| appkit_screen_to_core(screen_pt, primary_screen_height));

        let target_screen = NSScreen::screens(m)
            .iter()
            .find(|s| {
                let f = s.frame();
                screen_pt.x >= f.origin.x
                    && screen_pt.x <= f.origin.x + f.size.width
                    && screen_pt.y >= f.origin.y
                    && screen_pt.y <= f.origin.y + f.size.height
            })
            .or_else(|| self.window().and_then(|w| w.screen()))
            .or_else(|| primary_screen);

        let visible_frame = target_screen
            .map(|s| s.visibleFrame())
            .or_else(|| self.window().map(|w| w.frame()))
            .unwrap_or_else(|| self.frame());

        let work_area = Rect {
            x: visible_frame.origin.x as f32,
            y: (primary_screen_height - (visible_frame.origin.y + visible_frame.size.height))
                as f32,
            width: visible_frame.size.width as f32,
            height: visible_frame.size.height as f32,
        };

        (core_screen_pt, work_area)
    }

    /// Converts this flipped view's root-local logical point to Core screen coordinates.
    fn root_to_screen_point(&self, point: Point) -> Option<Point> {
        let window = self.window()?;
        let m = mtm();
        let primary_height = NSScreen::screens(m)
            .firstObject()
            .or_else(|| NSScreen::mainScreen(m))
            .map(|screen| screen.frame().size.height)?;
        let window_point =
            self.convertPoint_toView(NSPoint::new(point.x as f64, point.y as f64), None);
        let native_screen = window.convertPointToScreen(window_point);
        Some(appkit_screen_to_core(native_screen, primary_height))
    }

    /// Inverse of `root_to_screen_point`; the AppKit Y-axis flip stays at this backend boundary.
    fn screen_to_root_point(&self, point: Point) -> Option<Point> {
        let window = self.window()?;
        let m = mtm();
        let primary_height = NSScreen::screens(m)
            .firstObject()
            .or_else(|| NSScreen::mainScreen(m))
            .map(|screen| screen.frame().size.height)?;
        let native_screen = core_screen_to_appkit(point, primary_height);
        let window_point = window.convertPointFromScreen(native_screen);
        let local = self.convertPoint_fromView(window_point, None);
        Some(Point {
            x: local.x as f32,
            y: local.y as f32,
        })
    }

    pub(crate) fn new() -> Retained<Self> {
        let m = mtm();
        let ivars = TreeHostIvars {
            tree: RefCell::new(None),
            render_tree: RefCell::new(None),
            native_containers: RefCell::new(HashMap::new()),
            native_owner_ids: RefCell::new(HashMap::new()),
            native_owner_elements: RefCell::new(HashMap::new()),
            native_measurements_unsettled: Cell::new(false),
            leaving_native_views: RefCell::new(Vec::new()),
            accessibility_elements: RefCell::new(HashMap::new()),
            accessibility_runtime: elwindui_core::accessibility::AccessibilityRuntime::new(),
            hosted_owner: RefCell::new(None),
            programmatic_focus: Cell::new(false),
            suppressed_native_ids: RefCell::new(HashSet::new()),
            replay_state: RefCell::new(ReplayState::default()),
            weak_self: RefCell::new(objc2::rc::Weak::default()),
            pointer: PointerDispatcher::new(),
            keyboard: KeyboardDispatcher::new(),
            tracking_area: RefCell::new(None),
            unconstrained_axes: Cell::new((false, false)),
            relaying_out: Cell::new(false),
            pending_dirty_ids: RefCell::new(Vec::new()),
            needs_another_pass: Cell::new(false),
            follow_up_due: Cell::new(false),
            pending_invalidation: Cell::new(None),
            only_unsettled_pending: Cell::new(false),
            last_layout_size: Cell::new(objc2_foundation::NSSize::new(-1.0, -1.0)),
            active: Cell::new(true),
            active_popup: RefCell::new(None),
            animation_runtime: AnimationRuntime::new(),
            display_link: RefCell::new(None),
            display_link_state: Box::new(AppKitDisplayLinkState {
                host: AtomicUsize::new(0),
                frame_queued: AtomicBool::new(false),
            }),
        };
        let this = Self::alloc(m).set_ivars(ivars);
        let this: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: NSRect::default()] };
        unsafe {
            let _: () = msg_send![&*this, setAccessibilityElement: true];
            let _: () = msg_send![&*this, setAccessibilityRole: NSAccessibilityGroupRole];
        }
        this.ivars()
            .display_link_state
            .host
            .store(Retained::as_ptr(&this) as usize, Ordering::Release);
        *this.ivars().weak_self.borrow_mut() = objc2::rc::Weak::from_retained(&this);
        accessibility::register_host(&this);
        let notifications = NSNotificationCenter::defaultCenter();
        unsafe {
            notifications.addObserver_selector_name_object(
                &*this as &AnyObject,
                sel!(elwinduiWindowDidResignKey:),
                Some(NSWindowDidResignKeyNotification),
                None,
            );
            notifications.addObserver_selector_name_object(
                &*this as &AnyObject,
                sel!(elwinduiApplicationDidResignActive:),
                Some(NSApplicationDidResignActiveNotification),
                None,
            );
        }
        this
    }

    /// Lazily creates and starts the host's display link. CVDisplayLink's callback runs on its
    /// private thread and only posts a coalesced main-thread layout wake-up; all Core/UI and
    /// AppKit mutation remains on the main thread.
    #[allow(deprecated)]
    fn start_animation_display_link(&self) {
        if self.ivars().display_link.borrow().is_none() {
            let mut raw = std::ptr::null_mut();
            let status =
                unsafe { CVDisplayLink::create_with_active_cg_displays(NonNull::from(&mut raw)) };
            if status != 0 || raw.is_null() {
                return;
            }
            let Some(link) = (unsafe { Retained::<CVDisplayLink>::from_raw(raw) }) else {
                return;
            };
            let state = self.ivars().display_link_state.as_ref() as *const _ as *mut c_void;
            let _ = unsafe { link.set_output_callback(Some(appkit_display_link_callback), state) };
            *self.ivars().display_link.borrow_mut() = Some(link);
        }
        if let Some(link) = self.ivars().display_link.borrow().as_ref() {
            let _ = link.start();
        }
    }

    #[allow(deprecated)]
    fn stop_animation_display_link(&self) {
        if let Some(link) = self.ivars().display_link.borrow().as_ref() {
            let _ = link.stop();
        }
        self.ivars()
            .display_link_state
            .frame_queued
            .store(false, Ordering::Release);
    }

    /// Converts `event`'s own position/modifiers/timestamp and feeds it, together with `kind`, to
    /// `PointerDispatcher::handle` against whatever tree this view currently hosts — the single
    /// entry point every `mouseDown:`/`mouseUp:`/`mouseMoved:`/... override above funnels through.
    /// A no-op if no tree is hosted yet. Returns `PointerDispatcher::handle`'s result: whether a
    /// wheel event was handled.
    fn dispatch_pointer(&self, event: &NSEvent, kind: RawPointerEventKind) -> bool {
        // `isFlipped` is `true` (see that override above), so this is already this view's own
        // top-left-origin local space — the same space `elwindui_core::ui::hit_test`'s `at`
        // expects, matching `elwindui_core::ui::layout_root`'s own coordinate convention.
        let location = self.convertPoint_fromView(event.locationInWindow(), None);
        let root_position = Point {
            x: location.x as f32,
            y: location.y as f32,
        };
        self.dispatch_pointer_at(
            root_position,
            self.root_to_screen_point(root_position),
            nsevent_modifiers(event),
            kind,
            event.timestamp(),
        )
    }

    fn dispatch_pointer_at(
        &self,
        position: Point,
        screen_position: Option<Point>,
        modifiers: KeyModifiers,
        kind: RawPointerEventKind,
        timestamp: f64,
    ) -> bool {
        let tree = self.ivars().tree.borrow().clone();
        let Some(tree) = tree else { return false };
        self.ivars().pointer.handle(
            &tree,
            &self.ivars().keyboard.focus,
            RawPointerEvent {
                kind,
                position,
                screen_position,
                modifiers,
                timestamp_ms: timestamp * 1000.0,
            },
        )
    }

    /// Converts `event`'s own key/modifiers/repeat and feeds it, together with `is_down`, to
    /// `KeyboardDispatcher::handle_key` against whatever tree this view currently hosts. A no-op if
    /// no tree is hosted yet, or if `event` maps to no `Key` at all (`nsevent_key` returning `None`
    /// — practically never, since it always falls back to the raw character).
    /// Makes AppKit's first responder follow Core focus on `target` (Issues #341, #383): a native
    /// leaf becomes first responder itself, and a self-drawn target takes first responder back to
    /// this host when another view holds it. The move is marked programmatic for the
    /// `ElwinduiWindow::makeFirstResponder:` bridge; when Core already focuses `target` (keyboard
    /// traversal) the bridge's `set_focus` is a same-target no-op, so the acquisition mode and the
    /// once-only got/lost events stay as Core set them. AppKit may refuse the native view (an
    /// `NSSlider` without keyboard navigation); Core focus is then left as it is, and this host
    /// becomes first responder so the next key arrives where Core focus is, not in the host or
    /// control focus came from (Issue #342). Returns the element Core focus moved to meanwhile, if
    /// it did.
    fn sync_first_responder_to(
        &self,
        target: &Rc<dyn UIElementExt>,
    ) -> Option<Rc<dyn UIElementExt>> {
        let window = self.window()?;
        let watch = elwindui_core::focus::FocusWatch::new(target);
        let responder: Option<Retained<NSView>> =
            match self.native_view_for_owner(target.render_group_id()) {
                Some(native) => Some(native),
                None => {
                    let elsewhere = window.firstResponder().is_some_and(|current| {
                        !std::ptr::eq(
                            Retained::as_ptr(&current).cast::<()>(),
                            (self as *const Self).cast::<()>(),
                        )
                    });
                    elsewhere.then(|| Retained::into_super(self.retain()))
                }
            };
        if let Some(responder) = responder {
            let _guard = ProgrammaticFocusGuard::new(&self.ivars().programmatic_focus);
            let _ = window.makeFirstResponder(Some(&responder));
            // Asked of the window, not `acceptsFirstResponder`: a container such as the TabView's
            // root view does not claim to accept but takes it, and keys bubble from it to this host.
            let accepted = window
                .firstResponder()
                .and_then(|current| current.downcast::<NSView>().ok())
                .is_some_and(|current| is_descendant_or_same(&current, &responder));
            let superseded = watch
                .moved()
                .is_some_and(|moved| !Rc::ptr_eq(&moved, target));
            if !accepted && !superseded {
                let _ = window.makeFirstResponder(Some(self));
            }
        }
        watch.moved()
    }

    /// Scrolls every enclosing `NSScrollView`, innermost first, by the least amount that shows
    /// `target`, an element of this host. Axes without a scroller stay where they are.
    fn scroll_into_view(&self, target: &Rc<dyn UIElementExt>) {
        // A focus handler may have invalidated layout; the target's bounds must be current.
        if let Some(window) = self.window() {
            window.layoutIfNeeded();
        }
        let bounds = elwindui_core::focus::focus_bounds(target);
        let mut rect = NSRect::new(
            objc2_foundation::NSPoint::new(bounds.x.into(), bounds.y.into()),
            objc2_foundation::NSSize::new(bounds.width.into(), bounds.height.into()),
        );
        let mut view: Retained<NSView> = Retained::into_super(self.retain());
        while let Some(scroll) = view.enclosingScrollView() {
            let Some(document) = scroll.documentView() else {
                return;
            };
            rect = document.convertRect_fromView(rect, Some(&view));
            let clip = scroll.contentView();
            let viewport = clip.bounds();
            let offset = elwindui_core::focus::reveal_offset(
                core_rect(viewport),
                core_rect(rect),
                scroll.hasHorizontalScroller(),
                scroll.hasVerticalScroller(),
            );
            if offset.x != 0.0 || offset.y != 0.0 {
                let mut moved = viewport;
                moved.origin.x += f64::from(offset.x);
                moved.origin.y += f64::from(offset.y);
                clip.scrollToPoint(clip.constrainBoundsRect(moved).origin);
                scroll.reflectScrolledClipView(&clip);
            }
            // Outer scroll views show the part this one shows.
            let shown =
                elwindui_core::focus::visible_part(core_rect(clip.bounds()), core_rect(rect));
            rect = NSRect::new(
                objc2_foundation::NSPoint::new(shown.x.into(), shown.y.into()),
                objc2_foundation::NSSize::new(shown.width.into(), shown.height.into()),
            );
            rect = scroll.convertRect_fromView(rect, Some(&document));
            view = Retained::into_super(scroll);
        }
    }

    fn dispatch_key(&self, event: &NSEvent, is_down: bool) {
        let Some(key) = nsevent_key(event) else {
            return;
        };
        self.dispatch_raw_key(RawKeyEvent {
            kind: if is_down {
                RawKeyEventKind::Down {
                    is_repeat: event.isARepeat(),
                }
            } else {
                RawKeyEventKind::Up
            },
            key,
            modifiers: nsevent_modifiers(event),
            timestamp_ms: event.timestamp() * 1000.0,
        });
    }

    /// Tab (`backward`: Shift+Tab) that a native text control's field editor or text view turned
    /// into `insertTab:`/`insertBacktab:` instead of letting it reach this view's `keyDown:`
    /// (Issue #381). Runs the same Core path as a Tab typed on this view: `on_key_down` on the
    /// focused element first, then `move_focus` if unhandled, then the first responder follows.
    /// The nearest enclosing `TreeHost` of `view` takes it, since that host's tree holds the
    /// control and its `KeyboardDispatcher` owns that control's focus. Returns `false` when `view`
    /// has no enclosing host, so the caller leaves the command to AppKit.
    pub(crate) fn dispatch_tab_from_native(view: &NSView, backward: bool) -> bool {
        let mut current: Option<Retained<NSView>> = unsafe { view.superview() };
        let host = loop {
            let Some(candidate) = current else {
                return false;
            };
            match candidate.downcast::<TreeHost>() {
                Ok(host) => break host,
                Err(candidate) => current = unsafe { candidate.superview() },
            }
        };
        // The key event in flight (the Tab that produced the command) supplies modifiers, repeat
        // and timestamp; the command itself decides the direction.
        let event = objc2_app_kit::NSApplication::sharedApplication(mtm()).currentEvent();
        let key_event = event.as_ref().filter(|event| {
            event.r#type() == objc2_app_kit::NSEventType::KeyDown && event.keyCode() == 48
        });
        let mut modifiers = key_event
            .map(|event| nsevent_modifiers(event))
            .unwrap_or_default();
        modifiers.shift = backward;
        host.dispatch_raw_key(RawKeyEvent {
            kind: RawKeyEventKind::Down {
                is_repeat: key_event.is_some_and(|event| event.isARepeat()),
            },
            key: Key::Tab,
            modifiers,
            timestamp_ms: key_event.map_or(0.0, |event| event.timestamp() * 1000.0),
        });
        true
    }

    fn dispatch_raw_key(&self, raw: RawKeyEvent) {
        let tree = self.ivars().tree.borrow().clone();
        let Some(tree) = tree else { return };
        // Tab traversal reaches the target's host through `FocusHost::follow_keyboard_focus`.
        self.ivars().keyboard.handle_key(&tree, raw);
    }

    /// Hands an unmodified Return on to the window's key equivalents after Core has seen it, so a
    /// native `is_default` button (`keyEquivalent "\r"`) fires even while this view is first
    /// responder (Issue #329). Like WinUI3, whose host never marks the XAML key event handled, the
    /// default button fires whether or not Core handled the key. No other key goes on: this view
    /// still never returns keys to `super`, so unhandled keys do not beep.
    fn forward_default_button_key(&self, event: &NSEvent) {
        if !is_default_button_key(event.keyCode(), nsevent_modifiers(event)) {
            return;
        }
        if let Some(window) = self.window() {
            let _ = window.performKeyEquivalent(event);
        }
    }

    /// A navigation key that reached this view by bubbling up from a native descendant that is
    /// first responder (an `NSSlider` does not consume arrows in `keyDown:` itself) continues up
    /// to the window after Core has seen it, so the window turns it into the native
    /// command (`moveRight:` and so on) for that control (Issue #341). Only the navigation keys
    /// of `is_native_command_key` continue: Tab stays with Core's focus navigation and Return
    /// with `forward_default_button_key`, so neither is handled twice. A key aimed at this view
    /// itself still stops here, so unhandled keys on ElwindUI content do not beep.
    fn continue_native_key_down(&self, event: &NSEvent) {
        if !is_native_command_key(event.keyCode()) {
            return;
        }
        let Some(window) = self.window() else {
            return;
        };
        let bubbled = window.firstResponder().is_some_and(|responder| {
            !std::ptr::eq(
                Retained::as_ptr(&responder).cast::<()>(),
                (self as *const Self).cast::<()>(),
            ) && responder
                .downcast_ref::<NSView>()
                .is_some_and(|view| view.isDescendantOf(self))
        });
        if bubbled {
            // Straight to the window, the end of the responder chain: walking `super` would pass
            // through any ancestor `TreeHost` (this host nested in a TabView page or ScrollView),
            // which would dispatch the same key to its own Core focus.
            unsafe {
                let _: () = msg_send![&*window, keyDown: event];
            }
        }
    }

    /// `event.characters()` (post-modifier, pre-IME — see `nsevent_key`'s own doc comment on the
    /// same "no full `NSTextInputClient`" limitation) fed to `KeyboardDispatcher::handle_text_input`
    /// as `on_text_input`, filtered to a single non-control character. Control keys (arrows, Tab,
    /// Enter, Escape, function keys, ...) also produce a non-empty `characters()` string on macOS —
    /// excluding `Unicode` control-category characters keeps those from misfiring as text input.
    fn dispatch_text_input(&self, event: &NSEvent) {
        let tree = self.ivars().tree.borrow().clone();
        let Some(tree) = tree else { return };
        let Some(text) = event.characters().map(|s| s.to_string()) else {
            return;
        };
        if text.is_empty() || text.chars().any(|c| c.is_control()) {
            return;
        }
        self.ivars()
            .keyboard
            .handle_text_input(&tree, RawTextInputEvent { text });
    }

    /// The effective appearance changed: keep the strongest pending kind (at least `Render`) and
    /// make sure a pass follows. Inside `relayout()` (a reentrant notification, e.g. user code run
    /// from a native focus change forcing `appearance`) `setNeedsLayout(true)` may be dropped when
    /// AppKit's own layout pass ends, so defer it through `needs_another_pass`, exactly like a
    /// reentrant `request_relayout` (Issue #384). Touches only `Cell`s.
    pub(crate) fn request_appearance_repaint(&self) {
        let previous = self.ivars().pending_invalidation.get();
        self.ivars().pending_invalidation.set(Some(
            previous.map_or(InvalidationKind::Render, |p| {
                p.max(InvalidationKind::Render)
            }),
        ));
        if self.ivars().relaying_out.get() {
            self.ivars().needs_another_pass.set(true);
        }
        self.setNeedsLayout(true);
    }

    /// Replaces this host's entire content, discarding whatever native subviews were there before.
    pub(crate) fn set_tree(&self, tree: Rc<dyn UIElementExt>) {
        self.cancel_and_unregister_current_tree();
        for old in self.subviews().iter() {
            old.removeFromSuperview();
        }
        self.ivars().native_containers.borrow_mut().clear();
        self.ivars().native_owner_ids.borrow_mut().clear();
        self.ivars().native_owner_elements.borrow_mut().clear();
        self.ivars().suppressed_native_ids.borrow_mut().clear();
        *self.ivars().replay_state.borrow_mut() = ReplayState::default();
        let weak_self = self.ivars().weak_self.borrow().clone();
        tree.as_ui_element()
            .set_invalidate_host(Some(Rc::new(AppKitRelayoutHost(weak_self.clone()))));
        tree.as_ui_element()
            .set_coordinate_host(Some(Rc::new(AppKitCoordinateHost(weak_self.clone()))));
        tree.as_ui_element()
            .set_pointer_gesture_host(Some(Rc::new(AppKitPointerGestureHost(weak_self.clone()))));
        tree.as_ui_element()
            .set_animation_frame_host(Some(Rc::new(AppKitAnimationFrameHost(weak_self.clone()))));
        tree.as_ui_element()
            .set_focus_host(Some(Rc::new(AppKitFocusHost(weak_self))));
        tree.as_ui_element()
            .set_accessibility_host(Some(Rc::new(AppKitAccessibilityHost(
                self.ivars().weak_self.borrow().clone(),
            ))));
        self.ivars().keyboard.focus.clear_focus();
        self.ivars().keyboard.shortcuts().clear();
        self.ivars().keyboard.shortcuts().collect_from_tree(&tree);
        if let Some(owner) = self.hosted_owner() {
            elwindui_core::ui::link_hosted_content(&tree, &owner);
        }
        *self.ivars().tree.borrow_mut() = Some(tree);
        *self.ivars().render_tree.borrow_mut() = None;
        self.rebuild_accessibility();
        self.invalidateIntrinsicContentSize();
        self.relayout();
    }

    /// Clears this host's tree and releases native compositor islands and focus.
    pub(crate) fn clear_tree(&self) {
        self.cancel_and_unregister_current_tree();
        for old in self.subviews().iter() {
            old.removeFromSuperview();
        }
        self.ivars().native_containers.borrow_mut().clear();
        self.ivars().native_owner_ids.borrow_mut().clear();
        self.ivars().native_owner_elements.borrow_mut().clear();
        self.ivars().suppressed_native_ids.borrow_mut().clear();
        *self.ivars().replay_state.borrow_mut() = ReplayState::default();
        self.ivars().keyboard.focus.clear_focus();
        self.ivars().keyboard.shortcuts().clear();
        self.ivars().accessibility_runtime.clear();
        self.ivars().accessibility_elements.borrow_mut().clear();
        *self.ivars().tree.borrow_mut() = None;
        *self.ivars().render_tree.borrow_mut() = None;
    }

    fn cancel_and_unregister_current_tree(&self) {
        let old_tree = self.ivars().tree.borrow().clone();
        if let Some(old_tree) = old_tree {
            self.ivars().pointer.cancel_for_subtree(&old_tree);
            old_tree.set_invalidate_host(None);
            old_tree.set_coordinate_host(None);
            old_tree.set_pointer_gesture_host(None);
            old_tree.set_animation_frame_host(None);
            old_tree.set_focus_host(None);
            if let Some(owner) = self.hosted_owner() {
                elwindui_core::ui::unlink_hosted_content(&old_tree, &owner);
            }
            old_tree.set_accessibility_host(None);
        }
    }

    pub(crate) fn rebuild_accessibility(&self) {
        let snapshot_changed = if !self.ivars().active.get() {
            let before = self.ivars().accessibility_runtime.revision();
            self.ivars().accessibility_runtime.clear();
            before != self.ivars().accessibility_runtime.revision()
        } else {
            self.ivars()
                .tree
                .borrow()
                .as_ref()
                .map(|tree| {
                    let before = self.ivars().accessibility_runtime.revision();
                    self.ivars().accessibility_runtime.rebuild(tree);
                    before != self.ivars().accessibility_runtime.revision()
                })
                .unwrap_or_else(|| {
                    let before = self.ivars().accessibility_runtime.revision();
                    self.ivars().accessibility_runtime.clear();
                    before != self.ivars().accessibility_runtime.revision()
                })
        };
        if snapshot_changed {
            unsafe {
                NSAccessibilityPostNotification(
                    self as &AnyObject,
                    NSAccessibilityLayoutChangedNotification,
                );
            }
            // A nested host's root is not public: the host it is spliced into re-enumerates.
            accessibility::notify_owning_hosts(self);
        }
    }

    #[cfg(feature = "accessibility-regression")]
    pub(crate) fn accessibility_children_count_for_regression(&self) -> usize {
        accessibility::children_for_host(self, None)
            .map(|children| children.len())
            .unwrap_or(0)
    }

    /// Issue #162 §3.18: closes this host's own active custom popup/context-menu surface, if any —
    /// see `close_active_popup_slot`'s own doc comment for the reentrancy-safety reasoning. Shared
    /// by the existing request-replacement paths above and the owner `Window::unmount_override`
    /// path (`native_ui::window.rs`).
    pub(crate) fn close_active_popup(&self) {
        close_active_popup_slot(&self.ivars().active_popup);
    }

    /// Focuses the specified element within this host's focus tracker.
    pub(crate) fn focus_element(&self, element: &Rc<dyn UIElementExt>) {
        self.ivars()
            .keyboard
            .focus
            .set_focus(element, FocusState::Programmatic);
    }

    /// Opts this host's own `relayout` into measuring `width`/`height` unconstrained (`f32::
    /// INFINITY`) rather than against `self.frame()`'s current size — see `TreeHostIvars::
    /// unconstrained_axes`'s own doc comment. `InnerScrollView` calls this once, at construction,
    /// on its nested content host; every other host leaves both `false` (the default).
    pub(crate) fn set_unconstrained_axes(&self, width: bool, height: bool) {
        self.ivars().unconstrained_axes.set((width, height));
    }

    /// The authoritative pixels-per-point scale for everything this host paints — the value every
    /// hand-built `CALayer` in `replay_group`/`render::*` must be stamped with (see
    /// `render::add_sublayer_scaled`) since Core Animation does not inherit `contentsScale` from a
    /// superlayer the way it does for a layer-backed view's own backing layer.
    ///
    /// Sourced from `self.window().backingScaleFactor()` rather than `self.layer().
    /// contentsScale()`: the latter is itself derived by AppKit *from* `backingScaleFactor`, so
    /// depending on it would make this value sensitive to whether AppKit has already refreshed the
    /// backing layer before `layout` runs on a given pass. Falls back to `NSScreen::mainScreen`'s
    /// scale, then `1.0`, for a host laid out before it is attached to a window — e.g.
    /// `InnerScrollView`'s nested content host and `InnerTabView`'s per-tab hosts, both of which
    /// call `relayout` during construction.
    pub(crate) fn backing_scale_factor(&self) -> objc2_core_foundation::CGFloat {
        if let Some(window) = self.window() {
            return window.backingScaleFactor();
        }
        if let Some(screen) = objc2_app_kit::NSScreen::mainScreen(mtm()) {
            return screen.backingScaleFactor();
        }
        1.0
    }

    /// Activates or suppresses this host's own layout/render participation — the mechanism behind
    /// `InnerTabView`'s non-selected tabs (docs/design/runtime/layout_design.md): a
    /// suppressed host keeps its `tree` (so a previously-shown-then-hidden tab doesn't lose any
    /// state) but discards `render_tree` and every retained backend resource that tree produced
    /// (`CALayer`s, native control islands, image/vector-raster caches), and `relayout_inner`
    /// (called below) refuses to do any measure/arrange/render work while suppressed — including
    /// the `layout()` calls AppKit's own autoresizing mask machinery keeps firing on every
    /// `content_container` resize for every tab host, not just the selected one.
    ///
    /// Reactivating forces a full `Measure` pass at this host's *current* frame size (not
    /// whatever size it had when last active) — a suppressed host still gets resized by its
    /// superview's autoresizing mask, so its `frame` may well have changed while suppressed, and
    /// no `relayout_inner` pass ran to notice.
    /// The element Core currently treats as focused in this host's tree (native peer regression).
    #[cfg(feature = "native-peer-regression")]
    pub(crate) fn focused_element(&self) -> Option<Rc<dyn UIElementExt>> {
        self.ivars().keyboard.focus.focused()
    }

    pub(crate) fn set_active(&self, active: bool) {
        if self.ivars().active.get() == active {
            return;
        }
        self.ivars().active.set(active);
        // Layout reflow is presentation of the retained tree this host is about to drop (or has
        // dropped): discard it at both edges so no stale displacement, intent, or reflow frame
        // survives an inactive period. Other animation channels are untouched.
        self.ivars().animation_runtime.discard_layout_reflows();
        if active {
            self.ivars()
                .last_layout_size
                .set(objc2_foundation::NSSize::new(-1.0, -1.0));
            self.relayout();
        } else {
            // Clear the Core semantic projection before releasing visual/native resources. The
            // retained Core tree and cached synthetic AX objects remain alive, but their IDs are
            // no longer current owners while this host is inactive.
            self.rebuild_accessibility();
            self.stop_animation_display_link();
            self.ivars().pointer.cancel();
            // Focus leaves a hidden page for the control owning it (Issue #342). Whatever still
            // holds first responder in here is handed to the enclosing host, since keys sent to a
            // hidden view reach no host.
            let tree = self.ivars().tree.borrow().clone();
            let held_focus =
                tree.is_some_and(|tree| elwindui_core::focus::release_deactivated_host(&tree));
            if self.ivars().active.get() {
                // A focus handler showed this page again.
                return;
            }
            self.hand_first_responder_to_enclosing_host(held_focus);
            // `relayout_inner`'s own GC (the `retain` calls below) only runs during a relayout
            // pass, which a suppressed host by definition no longer gets — so every currently-
            // attached CALayer/NSView must be detached here, explicitly, before the caches that
            // own them are dropped.
            for container in self.ivars().replay_state.borrow().group_layers.values() {
                container.removeFromSuperlayer();
            }
            // The element Core treats as focused when deactivation starts; an inactive host has no
            // valid focus, so it is released below unless something else already moved it.
            let focused_before = self.ivars().keyboard.focus.focused();
            let identities: Vec<usize> = self
                .ivars()
                .native_containers
                .borrow()
                .keys()
                .copied()
                .collect();
            for identity in identities {
                let _ = self.clear_native_focus_if_needed(identity);
            }
            let leaving = self.settled_native_views();
            // Detach outside the borrow: AppKit may call back into the host (Issue #361).
            let detached: Vec<_> = self
                .ivars()
                .native_containers
                .borrow_mut()
                .drain()
                .map(|(_, container)| container)
                .collect();
            for container in detached {
                container.removeFromSuperview();
            }
            for view in leaving {
                view.remember_detached_reading();
            }
            // Moving the first responder to the host reports the native loss synchronously, but
            // AppKit may refuse that move, or the move to nil is reported on a later turn
            // (`DeferredFocusLost`). Release the same owner explicitly here; `native_focus_lost`
            // matches the owner, so a focus that already left, or moved to another element in the
            // meantime, is untouched and a later deferred loss finds nothing to clear (Issue #361
            // review P1).
            if let Some(before) = focused_before {
                let focus = &self.ivars().keyboard.focus;
                if focus
                    .focused()
                    .is_some_and(|current| Rc::ptr_eq(&current, &before))
                {
                    elwindui_core::focus::native_focus_lost(focus, before.render_group_id());
                }
            }
            self.ivars().native_owner_ids.borrow_mut().clear();
            self.ivars().native_owner_elements.borrow_mut().clear();
            self.ivars().suppressed_native_ids.borrow_mut().clear();
            *self.ivars().render_tree.borrow_mut() = None;
            *self.ivars().replay_state.borrow_mut() = ReplayState::default();
        }
    }

    /// Reflects the current `tree`'s layout and paint state into real `NSView`/`CALayer` state.
    /// Wraps `relayout_inner` with the reentrancy guard `AppKitRelayoutHost::request_relayout`
    /// relies on (`relaying_out`/`pending_dirty_ids`/`needs_another_pass` — see those fields' own
    /// doc comments): a reentrant `request_relayout` during `relayout_inner` (e.g. a
    /// `NativeControl` focus change synchronously running user code that calls `invalidate()`)
    /// cannot safely `render_tree.borrow_mut()` while `relayout_inner`'s own replay pass still
    /// holds `render_tree` borrowed, so it defers its `mark_dirty` instead — this is what applies
    /// that deferred work once `relayout_inner` returns.
    fn relayout(&self) {
        self.ivars().relaying_out.set(true);
        self.ivars().follow_up_due.set(false);
        // A measurement made before the window was attached, or before its scale changed, can be
        // settled by now; this pass must not reuse it.
        self.settle_native_measurements();
        self.take_deferred_requests();
        self.relayout_inner();
        // Measure the settled sizes now. A follow-up requested through `setNeedsLayout` would show
        // the provisional sizes first, and AppKit drops one made inside `layout`. Such a pass also
        // serves every request deferred before it, and its own measurements are checked in
        // turn: Measure may push a new text style, which makes a size provisional again.
        let mut unsettled = self.settle_native_measurements();
        for _ in 0..MAX_NATIVE_CORRECTION_PASSES {
            if !unsettled {
                break;
            }
            self.take_deferred_requests();
            self.relayout_inner();
            unsettled = self.settle_native_measurements();
        }
        // An unstable native size is not retried on its own, which could repeat forever: the owners
        // stay measure-invalid, so the next update for any reason measures them again. Other
        // requests deferred by the last pass still get their follow-up from `finish_relayout`.
        if unsettled && !self.ivars().native_measurements_unsettled.get() {
            eprintln!(
                "[elwindui-backend-appkit] a native control's size still changes after {MAX_NATIVE_CORRECTION_PASSES} correction passes; its layout may be stale until the next update"
            );
        }
        self.ivars().native_measurements_unsettled.set(unsettled);
        self.ivars().relaying_out.set(false);
        self.finish_relayout();
    }

    /// Hands the requests deferred so far to the `relayout_inner` that the caller runs next.
    fn take_deferred_requests(&self) {
        self.ivars().needs_another_pass.set(false);
        self.apply_pending_dirty_marks();
    }

    /// Marks the groups whose reentrant requests arrived while a pass held `render_tree`.
    fn apply_pending_dirty_marks(&self) {
        let pending: Vec<u64> = self
            .ivars()
            .pending_dirty_ids
            .borrow_mut()
            .drain(..)
            .collect();
        if !pending.is_empty() {
            if let Some(render_tree) = self.ivars().render_tree.borrow_mut().as_mut() {
                for id in pending {
                    render_tree.mark_dirty(id);
                }
            }
        }
    }

    /// The readiness check for native measurements (`layout_design.md` "Layout result reuse",
    /// Issue #393): a control's natural size is final only after its own AppKit layout in this
    /// window, which Core's Measure runs before. Invalidates every owner whose measured size
    /// turned out to be provisional and returns whether there was one; the caller then runs
    /// `relayout_inner` while its pass limit allows. Runs outside `relayout_inner`, with no host
    /// borrow held and `relaying_out` set.
    fn settle_native_measurements(&self) -> bool {
        let mut changed = false;
        let requested = self.ivars().pending_invalidation.get() > Some(InvalidationKind::Render)
            && !self.ivars().only_unsettled_pending.get();
        for (owner, view) in self.hosted_native_views() {
            if view.measurement_settled_differently() {
                // Whether this gets another pass is the caller's decision; a request that anything
                // else deferred must survive it.
                let deferred = self.ivars().needs_another_pass.get();
                owner.invalidate_measure();
                self.ivars().needs_another_pass.set(deferred);
                changed = true;
            }
        }
        if changed {
            self.ivars().only_unsettled_pending.set(!requested);
        }
        changed
    }

    /// The hosted native leaves whose current AppKit size is the one Core holds. Taken just before
    /// they leave the window, so that `remember_detached_reading` just after pairs both readings
    /// of the same content.
    fn settled_native_views(&self) -> Vec<AnyView> {
        self.hosted_native_views()
            .into_iter()
            .map(|(_, view)| view)
            .filter(AnyView::holds_settled_size)
            .collect()
    }

    /// Whether the last update gave up on a native size (native peer regression).
    #[cfg(feature = "native-peer-regression")]
    pub(crate) fn native_measurements_unsettled(&self) -> bool {
        self.ivars().native_measurements_unsettled.get()
    }

    /// The native leaves with an island in this host, with their Core owners.
    fn hosted_native_views(&self) -> Vec<(Rc<dyn UIElementExt>, AnyView)> {
        let owners: Vec<_> = self
            .ivars()
            .native_owner_elements
            .borrow()
            .values()
            .filter_map(std::rc::Weak::upgrade)
            .collect();
        owners
            .into_iter()
            .filter_map(|owner| {
                let view = owner
                    .try_as_native_control()?
                    .downcast_ref::<AnyView>()?
                    .clone();
                Some((owner, view))
            })
            .collect()
    }

    /// The tail of `relayout()` after `relaying_out` is cleared: applies dirty marks and the
    /// follow-up pass that reentrant requests deferred while the pass held `render_tree`.
    pub(crate) fn finish_relayout(&self) {
        self.rebuild_accessibility();

        self.apply_pending_dirty_marks();
        if self.ivars().needs_another_pass.take() {
            self.setNeedsLayout(true);
            self.request_follow_up_on_next_turn();
        }
    }

    /// AppKit drops a `setNeedsLayout` made inside `layout`, which is where `finish_relayout`
    /// usually runs. Repeats the request on the next main-loop turn unless an update has run by
    /// then.
    fn request_follow_up_on_next_turn(&self) {
        if self.ivars().follow_up_due.replace(true) {
            return;
        }
        // Retained for the one turn, as for the display link: the block must be `Send`.
        let retained = Retained::into_raw(self.retain()) as usize;
        dispatch2::DispatchQueue::main().exec_async(move || {
            // SAFETY: the pointer comes from `into_raw` above, and this runs once on the main thread.
            let Some(host) = (unsafe { Retained::<TreeHost>::from_raw(retained as *mut TreeHost) })
            else {
                return;
            };
            if host.ivars().follow_up_due.take() {
                host.setNeedsLayout(true);
            }
        });
    }

    fn relayout_inner(&self) {
        use elwindui_core::base::Size;

        let animation_active = self.ivars().animation_runtime.tick_now();
        if animation_active {
            self.start_animation_display_link();
        } else {
            self.stop_animation_display_link();
        }

        // A suppressed host (`set_active(false)` — e.g. a `TabView`'s non-selected tab) does no
        // measure/arrange/render work at all, including for a pass `layout()` triggered for
        // reasons that have nothing to do with this specific host (a window resize propagating
        // through AppKit's own autoresizing mask machinery hits every tab's content host, not just
        // the selected one). `render_tree`/`replay_state` were already torn down by `set_active`
        // itself, so there is nothing here to reconcile against even if this didn't return early.
        if !self.ivars().active.get() {
            return;
        }

        // Suppresses Core Animation's implicit ~0.25s property animations for this whole pass —
        // see `ImplicitAnimationGuard`'s own doc comment. `_animation_guard` is never read; its
        // `Drop` (running whichever of this function's several early `return`s is taken) is the
        // entire point.
        let _animation_guard = crate::render::ImplicitAnimationGuard::begin();

        let frame = self.frame();
        let (unconstrained_width, unconstrained_height) = self.ivars().unconstrained_axes.get();
        let available = Size {
            width: if unconstrained_width {
                f32::INFINITY
            } else {
                frame.size.width as f32
            },
            height: if unconstrained_height {
                f32::INFINITY
            } else {
                frame.size.height as f32
            },
        };
        let tree = self.ivars().tree.borrow();
        let Some(tree) = tree.as_ref() else { return };

        // `layout` (the NSView override that calls `relayout`) fires for reasons other than our
        // own `request_relayout` — a window resize chief among them — so a frame change always
        // forces `Measure` regardless of what (if anything) was actually requested. Several
        // `request_relayout` calls since the last pass already coalesced to their strongest kind
        // (`AppKitRelayoutHost::request_relayout`'s own `max`); `None` (nothing was explicitly
        // requested — e.g. the very first pass from `set_tree`) also defaults to `Measure`, the
        // only kind safe to assume with no other information.
        let requested = self.ivars().pending_invalidation.take();
        let frame_changed = self.ivars().last_layout_size.get() != frame.size;
        // A root with no retained render tree yet (just installed by `set_tree`, or reactivated)
        // has never been laid out by this host, and `RenderTree::new` needs a laid-out root. A
        // pending `Render` (e.g. from `viewDidChangeEffectiveAppearance`, Issue #384) must not
        // skip that first `Measure`.
        let fresh_root = self
            .ivars()
            .render_tree
            .borrow()
            .as_ref()
            .is_none_or(|render_tree| render_tree.root_id() != tree.render_group_id());
        let kind = if frame_changed || fresh_root {
            InvalidationKind::Measure
        } else {
            requested.unwrap_or(InvalidationKind::Measure)
        };
        self.ivars().last_layout_size.set(frame.size);

        if kind != InvalidationKind::Render {
            layout_root(tree, available);
            // `InnerScrollView`'s content host (`unconstrained_axes` set via
            // `set_unconstrained_axes`) grows to its own content's natural size on whichever axis is
            // unconstrained, rather than staying clamped to `frame`'s (possibly stale, possibly
            // zero-on-first-layout) size — every other host has both axes `false` and this is a no-op.
            if unconstrained_width || unconstrained_height {
                let new_size = resolve_unconstrained_host_size(
                    frame.size,
                    (unconstrained_width, unconstrained_height),
                    tree.measured_size(),
                    tree.arranged_width(),
                    tree.arranged_height(),
                );
                if new_size.width != frame.size.width || new_size.height != frame.size.height {
                    self.setFrame(NSRect::new(frame.origin, new_size));
                }
            }
        }
        // `Render` skips `layout_root` above, but `reconcile` below still runs — since Render
        // invalidation never clears `arranged_*`, `reconcile_render_group` recomputes the exact
        // same `offset`/`size`/`clip` it always would, so this reconcile is provably equivalent to
        // what today's always-runs-`layout_root` path already produced; only the (redundant)
        // measure/arrange work itself is skipped.
        {
            let mut retained_tree = self.ivars().render_tree.borrow_mut();
            if retained_tree
                .as_ref()
                .is_some_and(|render_tree| render_tree.root_id() == tree.render_group_id())
            {
                retained_tree
                    .as_mut()
                    .expect("checked above")
                    .reconcile::<AnyView>(tree);
            } else {
                *retained_tree = Some(elwindui_core::graphics::RenderTree::new::<AnyView>(tree));
            }
        }
        let render_tree = self.ivars().render_tree.borrow();
        let Some(render_tree) = render_tree.as_ref() else {
            return;
        };

        // `setWantsLayer` is idempotent in AppKit itself, but calling it every pass is still an
        // avoidable message send — only the very first pass needs it.
        if self.layer().is_none() {
            self.setWantsLayer(true);
        }
        let layer = self.layer().expect("wantsLayer(true) implies a layer");

        let mut live_native_controls = HashSet::new();
        let mut live_group_ids = HashSet::new();
        let mut live_image_ids = HashSet::new();
        let mut live_vector_image_ids = HashSet::new();
        let mut new_group_order = Vec::new();
        let mut new_native_order = Vec::new();
        let mut state = self.ivars().replay_state.borrow_mut();
        // Resolved once per pass under this view's own effective appearance (Issue #384).
        state.default_text_color = crate::render::resolved_label_color(
            &objc2_app_kit::NSAppearanceCustomization::effectiveAppearance(&**self as &NSView),
        );
        replay_group(
            self,
            &layer,
            &render_tree.root,
            elwindui_core::base::Point { x: 0.0, y: 0.0 },
            None,
            elwindui_core::base::AffineTransform::identity(),
            1.0,
            self.backing_scale_factor(),
            &mut live_native_controls,
            &mut live_group_ids,
            &mut live_image_ids,
            &mut live_vector_image_ids,
            &mut new_group_order,
            &mut new_native_order,
            &mut state,
        );
        state
            .image_cache
            .retain(|id, _| live_image_ids.contains(id));
        state
            .vector_raster_cache
            .retain(|id, _| live_vector_image_ids.contains(id));
        state.group_layers.retain(|id, container| {
            if live_group_ids.contains(id) {
                true
            } else {
                container.removeFromSuperlayer();
                false
            }
        });
        state
            .group_cache
            .retain(|id, _| live_group_ids.contains(id));

        // Z-order repair: `replay_group` only `addSublayer`s a container the first time it's ever
        // created (see that function's own doc comment) — a group whose position in the traversal
        // order moved (a list reorder, a tab switch, an item insert/delete elsewhere in the tree)
        // needs its container moved too. Comparing traversal orders makes "nothing moved" (by far
        // the common case — a static UI's steady-state relayout) provably free: this whole block,
        // and therefore any `addSublayer` call, is skipped entirely.
        //
        // Re-`addSublayer`ing every entry in `new_group_order`, in order, rather than computing a
        // minimal set of moves: `root_layer.setSublayers(...)` can't be used here since AppKit
        // interleaves each native control's own backing layer into this same array (see the
        // native-control z-order comment below) — replacing the array wholesale would detach every
        // one of them. `insertSublayer:atIndex:` has the same problem from the other direction: an
        // index computed from `new_group_order` alone is an index into a *paint-only* sequence, not
        // into the real (paint + native) array. Re-adding in order sidesteps both — AppKit moves an
        // already-attached sublayer to the top of the array rather than duplicating it, so a plain
        // ordered pass reproduces `new_group_order`'s relative order at the top of whatever native
        // layers are already interleaved below.
        let group_order_changed = state.group_order != new_group_order;
        // AppKit is called only after `replay_state` is released (Issue #361): collect the
        // containers in order first.
        let reordered_groups: Vec<_> = if group_order_changed {
            new_group_order
                .iter()
                .filter_map(|id| state.group_layers.get(id).cloned())
                .collect()
        } else {
            Vec::new()
        };
        if group_order_changed {
            state.group_order = new_group_order;
        }
        let native_order_changed = state.native_order != new_native_order;
        if native_order_changed {
            state.native_order = new_native_order;
        }
        drop(state);
        for container in &reordered_groups {
            crate::render::stats::bump(|s| s.add_sublayer_calls += 1);
            layer.addSublayer(container);
        }
        // Like a hidden view in AppKit itself, a native control whose owner is still in the
        // hosted tree but no longer rendered keeps its container (and its state) attached,
        // hidden in place; only an owner that left the tree detaches it (#350).
        let hosted_root = self.ivars().tree.borrow().clone();
        let hidden_in_place: HashSet<usize> = self
            .ivars()
            .native_owner_elements
            .borrow()
            .iter()
            .filter(|(identity, _)| !live_native_controls.contains(*identity))
            .filter(|(_, owner)| {
                owner
                    .upgrade()
                    .zip(hosted_root.as_ref())
                    .is_some_and(|(owner, root)| is_in_tree(&owner, root))
            })
            .map(|(identity, _)| *identity)
            .collect();
        let removed_ids: Vec<usize> = self
            .ivars()
            .native_containers
            .borrow()
            .keys()
            .filter(|identity| {
                !live_native_controls.contains(*identity) && !hidden_in_place.contains(*identity)
            })
            .copied()
            .collect();
        for identity in hidden_in_place.iter().chain(removed_ids.iter()) {
            // A hidden or detached view cannot stay first responder: move focus to the host
            // first, while no host state is borrowed (Issue #361).
            let _ = self.clear_native_focus_if_needed(*identity);
        }
        let mut detached = Vec::new();
        let mut hidden = Vec::new();
        self.ivars()
            .native_containers
            .borrow_mut()
            .retain(|identity, container| {
                if live_native_controls.contains(identity) {
                    true
                } else if hidden_in_place.contains(identity) {
                    hidden.push(container.clone());
                    true
                } else {
                    detached.push(container.clone());
                    false
                }
            });
        // Hiding can also resign a first responder AppKit refused to move above, so it runs
        // outside the borrow as well.
        for container in hidden {
            container.setHidden(true);
        }
        // `removeFromSuperview` can make AppKit resign a first responder inside the container
        // and call back into `ElwinduiWindow::makeFirstResponder:`, which reads
        // `native_containers`; detach only after that borrow is released (Issue #361).
        let detached_any = !detached.is_empty();
        for container in detached {
            container.removeFromSuperview();
        }
        // Core focus must not keep pointing at an element that left the hosted tree: the native
        // first responder has already moved to the host above (Issue #361).
        if detached_any {
            let focused = self.ivars().keyboard.focus.focused();
            if focused.is_some_and(|focused| {
                hosted_root
                    .as_ref()
                    .is_none_or(|root| !is_in_tree(&focused, root))
            }) {
                self.ivars().keyboard.focus.clear_focus();
            }
        }
        let kept = |identity: &usize| {
            live_native_controls.contains(identity) || hidden_in_place.contains(identity)
        };
        self.ivars()
            .native_owner_ids
            .borrow_mut()
            .retain(|identity, _| kept(identity));
        self.ivars()
            .native_owner_elements
            .borrow_mut()
            .retain(|identity, _| kept(identity));
        self.ivars()
            .suppressed_native_ids
            .borrow_mut()
            .retain(|identity| live_native_controls.contains(identity));
        // A repainted `RenderGroup` container whose *order* moved above (`group_order_changed`)
        // just moved back to the front of `root_layer`'s sublayers (see the Z-order repair comment
        // above). A native leaf's own island, though, is only ever `host.addSubview`ed once, the
        // first time it appears (`NativeIslandHost::attach_island`'s `is_new` guard in
        // `replay_commands`) — so a paint reorder would otherwise stack a paint layer right back on
        // top of a native control that didn't move, hiding it, even though the control itself is
        // still correctly laid out and attached. Run this restore loop only when paint topology
        // could plausibly have shifted (`group_order_changed`) or the native controls themselves
        // did (`native_order_changed`, e.g. one was added/removed/reordered this pass) — a static
        // UI's steady-state relayout takes neither branch, so `addSubview` is called zero times.
        // Iterating `new_native_order` (rather than the old `native_containers.values()`, a
        // `HashMap` whose iteration order was never actually deterministic) also fixes a latent
        // bug: the relative Z-order among multiple native controls used to be randomized every
        // pass instead of following paint traversal order like every other leaf here does.
        if group_order_changed || native_order_changed {
            // An ordered snapshot, so `addSubview`/`addSublayer` run with neither
            // `native_containers` nor `replay_state` borrowed (Issue #361).
            let ordered: Vec<_> = {
                let containers = self.ivars().native_containers.borrow();
                self.ivars()
                    .replay_state
                    .borrow()
                    .native_order
                    .iter()
                    .filter_map(|identity| containers.get(identity).cloned())
                    .collect()
            };
            for container in &ordered {
                crate::render::stats::bump(|s| s.subview_added += 1);
                self.addSubview(container);
                // `addSubview:` of a view that is already a subview does not reorder its
                // backing layer, so a paint container re-added above stays on top of it
                // (a white page over a TextArea after a tab close, Issue #334). Moving the
                // island's own backing layer back to the top restores paint order without
                // detaching the view (which would resign its first responder).
                if let Some(island_layer) = container.layer() {
                    layer.addSublayer(&island_layer);
                }
            }
        }
        // Cheap only relative to a `debug_assertions`/`render-stats` build that already pays for
        // `render::stats` bumps throughout this pass — a release build with neither never takes
        // this branch, so the `task_info` syscall and cache walk `record_memory_stats` does never
        // run there. See that method's own doc comment for why it isn't unconditional.
        #[cfg(any(test, debug_assertions, feature = "render-stats"))]
        {
            self.record_memory_stats();
            // Manual, opt-in observation point for the numbers `record_memory_stats` populates —
            // there is otherwise no way to read `render::stats::snapshot()` from outside the
            // process. `ELWINDUI_RENDER_STATS=1 cargo run -p <example>` prints one JSON-ish line
            // per relayout pass; see `docs/status/implementation_status.md` for how this feeds
            // the AppKit render-optimization work's per-step measurement table.
            if std::env::var_os("ELWINDUI_RENDER_STATS").is_some() {
                let s = crate::render::stats::snapshot();
                eprintln!(
                    "elwindui-render-stats groups_visited={} groups_rebuilt={} groups_cache_hit={} \
                     groups_updated_in_place={} layers_created={} layers_removed={} \
                     add_sublayer_calls={} subview_added={} cgpaths_created={} cgcolors_created={} \
                     text_layers_created={} attributed_strings_created={} setter_calls={} \
                     setter_calls_skipped={} image_cache_bytes={} vector_raster_cache_bytes={} \
                     process_footprint_bytes={} process_resident_bytes={}",
                    s.groups_visited,
                    s.groups_rebuilt,
                    s.groups_cache_hit,
                    s.groups_updated_in_place,
                    s.layers_created,
                    s.layers_removed,
                    s.add_sublayer_calls,
                    s.subview_added,
                    s.cgpaths_created,
                    s.cgcolors_created,
                    s.text_layers_created,
                    s.attributed_strings_created,
                    s.setter_calls,
                    s.setter_calls_skipped,
                    s.image_cache_bytes,
                    s.vector_raster_cache_bytes,
                    s.process_footprint_bytes,
                    s.process_resident_bytes,
                );
            }
        }
    }

    /// Looks up which live native leaf `container` (one of `native_containers`' own values — the
    /// per-widget island `host.addSubview`ed directly, not the leaf's own inner `NSView`) belongs
    /// to, returning that leaf's owning element's `render_group_id`. Used by
    /// `ElwinduiWindow::makeFirstResponder:` (see that method's own doc comment) to bridge a native
    /// OS focus change back into `elwindui_core::focus`. A linear scan is fine here — a single
    /// window typically hosts at most a handful of native controls at once.
    pub(crate) fn resolve_native_owner_id(&self, container: &NSView) -> Option<u64> {
        let identity = self
            .ivars()
            .native_containers
            .borrow()
            .iter()
            .find(|(_, v)| std::ptr::eq(v.as_ref() as &NSView, container))
            .map(|(identity, _)| *identity)?;
        self.ivars()
            .native_owner_ids
            .borrow()
            .get(&identity)
            .copied()
    }
}

/// The real, production `NativeIslandHost` — see that trait's own doc comment for why the replay
/// pass needs nothing else from a live view.
impl NativeIslandHost for TreeHost {
    fn island(&self, identity: usize, owner_id: u64) -> (Retained<NSView>, bool) {
        let existing = self
            .ivars()
            .native_containers
            .borrow()
            .get(&identity)
            .cloned();
        if let Some(container) = existing {
            // Rendered again after being hidden in place (see `relayout_inner`). AppKit is
            // called with no host state borrowed (Issue #361).
            if container.isHidden() {
                container.setHidden(false);
            }
            (Retained::into_super(container), false)
        } else {
            // Created before the map is borrowed; only the insert holds the borrow.
            let container = NativeIslandView::new();
            self.ivars()
                .native_containers
                .borrow_mut()
                .insert(identity, container.clone());
            self.ivars()
                .native_owner_ids
                .borrow_mut()
                .insert(identity, owner_id);
            let owner = self
                .ivars()
                .render_tree
                .borrow()
                .as_ref()
                .and_then(|tree| tree.visual_index.get(&owner_id).cloned());
            if let Some(owner) = owner {
                self.ivars()
                    .native_owner_elements
                    .borrow_mut()
                    .insert(identity, owner);
            }
            (Retained::into_super(container), true)
        }
    }

    fn attach_island(&self, container: &NSView, nsview: &NSView) {
        self.addSubview(container);
        container.addSubview(nsview);
    }

    fn project(
        &self,
        identity: usize,
        container: &NSView,
        transform: elwindui_core::base::AffineTransform,
        opacity: f32,
        input_enabled: bool,
    ) {
        let island = container
            .downcast_ref::<NativeIslandView>()
            .expect("native island container must be a NativeIslandView");
        if input_enabled {
            island.set_accessibility_state(NativeIslandAccessibilityState::Active);
            self.ivars()
                .suppressed_native_ids
                .borrow_mut()
                .remove(&identity);
        } else {
            self.ivars()
                .suppressed_native_ids
                .borrow_mut()
                .insert(identity);
            if !self.clear_native_focus_if_needed(identity) {
                // AppKit refused both the host and nil as the new first responder. Do not leave
                // a focused outgoing island interactive: detach its native subtree immediately;
                // Core still owns the outgoing Visual until its idempotent transition completion.
                container.removeFromSuperview();
            }
            island.set_accessibility_state(NativeIslandAccessibilityState::Exiting);
        }
        let needs_layer = transform != elwindui_core::base::AffineTransform::IDENTITY
            || (opacity - 1.0).abs() > f32::EPSILON;
        if needs_layer {
            if container.layer().is_none() {
                container.setWantsLayer(true);
            }
            if let Some(layer) = container.layer() {
                layer.setAnchorPoint(objc2_core_foundation::CGPoint::new(0.0, 0.0));
                layer.setAffineTransform(objc2_core_foundation::CGAffineTransform {
                    a: transform.m11 as f64,
                    b: transform.m12 as f64,
                    c: transform.m21 as f64,
                    d: transform.m22 as f64,
                    tx: transform.dx as f64,
                    ty: transform.dy as f64,
                });
                layer.setOpacity(opacity);
            }
        } else if let Some(layer) = container.layer() {
            layer.setAffineTransform(objc2_core_foundation::CGAffineTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                tx: 0.0,
                ty: 0.0,
            });
            layer.setOpacity(1.0);
            container.setWantsLayer(false);
        }
    }
}

impl TreeHost {
    /// Resigns AppKit focus for the native island owned by `owner_id`, if that owner is currently
    /// the window's first-responder subtree. Logical focus teardown must call this before an exit
    /// transition unmounts the element; waiting for the next render projection is too late when
    /// the animation runtime completes during the beginning of a relayout pass.
    /// The native control view of the island owned by `owner_id`, if this host has one.
    fn native_view_for_owner(&self, owner_id: u64) -> Option<Retained<NSView>> {
        let identity = self
            .ivars()
            .native_owner_ids
            .borrow()
            .iter()
            .find_map(|(identity, owner)| (*owner == owner_id).then_some(*identity))?;
        let container = self
            .ivars()
            .native_containers
            .borrow()
            .get(&identity)
            .cloned()?;
        container.subviews().firstObject()
    }

    fn clear_native_focus_for_owner(&self, owner_id: u64) -> bool {
        let identity =
            self.ivars()
                .native_owner_ids
                .borrow()
                .iter()
                .find_map(|(identity, current_owner)| {
                    (*current_owner == owner_id).then_some(*identity)
                });
        identity.is_none_or(|identity| self.clear_native_focus_if_needed(identity))
    }

    /// A press made this host first responder (AppKit does so before `mouseDown:`). If it left Core
    /// focus on an element of another host, that host takes first responder back, so the element
    /// keeps receiving keys as it does after such a press in its own host (Issue #454).
    fn return_keys_after_press(&self) {
        let still_first_responder = self
            .window()
            .and_then(|window| window.firstResponder())
            .and_then(|responder| responder.downcast::<TreeHost>().ok())
            .is_some_and(|host| std::ptr::eq(&*host, self));
        let tree = self.ivars().tree.borrow().clone();
        if let Some(tree) = tree.filter(|_| still_first_responder) {
            elwindui_core::focus::reclaim_keys_after_press(&tree);
        }
    }

    /// Makes the nearest enclosing `TreeHost` first responder if this host, or a view in it, is.
    /// `held_focus`: focus was in here, so the window itself being first responder means AppKit
    /// already took it from the view being hidden.
    fn hand_first_responder_to_enclosing_host(&self, held_focus: bool) {
        let Some(window) = self.window() else {
            return;
        };
        let held =
            window
                .firstResponder()
                .is_some_and(|responder| match responder.downcast::<NSView>() {
                    Ok(view) => view.isDescendantOf(self),
                    Err(_) => held_focus,
                });
        if !held {
            return;
        }
        let mut current = unsafe { self.superview() };
        while let Some(view) = current {
            match view.downcast::<TreeHost>() {
                Ok(host) => {
                    let _ = window.makeFirstResponder(Some(&host));
                    return;
                }
                Err(view) => current = unsafe { view.superview() },
            }
        }
    }

    fn clear_native_focus_if_needed(&self, identity: usize) -> bool {
        let Some(window) = self.window() else {
            return true;
        };
        let Some(responder) = window.firstResponder() else {
            return true;
        };
        let Ok(responder) = responder.downcast::<NSView>() else {
            return true;
        };
        let Some(container) = self
            .ivars()
            .native_containers
            .borrow()
            .get(&identity)
            .cloned()
        else {
            return true;
        };
        if !is_descendant_or_same(&responder, &container) {
            return true;
        }
        let _ = window.makeFirstResponder(Some(self));
        let still_focused = window
            .firstResponder()
            .and_then(|responder| responder.downcast::<NSView>().ok())
            .is_some_and(|responder| is_descendant_or_same(&responder, &container));
        if still_focused {
            let _ = window.makeFirstResponder(None);
            return !window
                .firstResponder()
                .and_then(|responder| responder.downcast::<NSView>().ok())
                .is_some_and(|responder| is_descendant_or_same(&responder, &container));
        }
        true
    }

    /// Populates `render::stats::RenderStats`'s memory fields (`image_cache_bytes`/
    /// `vector_raster_cache_bytes`/`process_footprint_bytes`/`process_resident_bytes`) from this
    /// host's current caches and the process's own task VM counters. Called from `relayout_inner`
    /// under the same `cfg(any(test, debug_assertions, feature = "render-stats"))` gate as every other
    /// `render::stats` counter, so a plain release build (no feature) never pays for the
    /// `task_info` syscall or the `O(cache size)` walk this does — see that call site.
    pub(crate) fn record_memory_stats(&self) {
        let state = self.ivars().replay_state.borrow();
        let image_cache_bytes: u64 = state
            .image_cache
            .values()
            .map(|image| crate::render::cgimage_bytes(image))
            .sum();
        let vector_raster_cache_bytes: u64 = state
            .vector_raster_cache
            .values()
            .map(|(_, _, _, image)| crate::render::cgimage_bytes(image))
            .sum();
        drop(state);
        let process_memory = crate::render::stats::process_memory();
        crate::render::stats::bump(|s| {
            s.image_cache_bytes = image_cache_bytes;
            s.vector_raster_cache_bytes = vector_raster_cache_bytes;
            s.process_footprint_bytes = process_memory.physical_footprint_bytes;
            s.process_resident_bytes = process_memory.resident_bytes;
        });
    }
}

/// Whether Core `element` is `root` or one of its visual descendants.
fn is_in_tree(element: &Rc<dyn UIElementExt>, root: &Rc<dyn UIElementExt>) -> bool {
    let mut current = Some(Rc::clone(element));
    while let Some(node) = current {
        if Rc::ptr_eq(&node, root) {
            return true;
        }
        current = node.visual_parent();
    }
    false
}

fn is_descendant_or_same(view: &NSView, ancestor: &NSView) -> bool {
    let mut current = Some(view.retain());
    while let Some(candidate) = current {
        if std::ptr::eq(&*candidate, ancestor) {
            return true;
        }
        current = unsafe { candidate.superview() };
    }
    false
}

/// PR #165 rereview remediation round 2, A6/T25 (Layer 2): closes `slot`'s own active custom
/// popup/context-menu surface, if any — extracted out of `TreeHost::close_active_popup` as a
/// free function over a bare `&RefCell<..>` (no `TreeHost`/native host construction needed) so
/// it is unit-testable without the main-thread-only native window/view construction every other
/// AppKit backend test involving a real host needs. `take()`s the slot *before* calling `close()`
/// so a reentrant close triggered from within `close()` itself (e.g. the popup's own `on_unmount`
/// closing the owner Window again, which reaches `Window::unmount_override` ->
/// `close_active_popup` -> this same function a second time) finds the slot already empty rather
/// than double-closing it or panicking on a nested `RefCell` borrow.
pub(crate) fn close_active_popup_slot(slot: &RefCell<Option<Rc<dyn PopupSurfaceHandle>>>) {
    let popup = slot.borrow_mut().take();
    if let Some(popup) = popup {
        popup.close();
    }
}

#[cfg(test)]
mod coordinate_conversion_tests {
    use super::*;

    #[test]
    fn appkit_and_core_screen_points_round_trip_with_y_flip() {
        let native = NSPoint::new(-320.0, 812.5);
        let core = appkit_screen_to_core(native, 1440.0);
        assert_eq!(
            core,
            Point {
                x: -320.0,
                y: 627.5
            }
        );
        assert_eq!(core_screen_to_appkit(core, 1440.0), native);
    }

    #[test]
    fn escape_is_the_only_appkit_key_that_cancels_a_pointer_gesture() {
        assert!(is_pointer_cancel_key(Some(Key::Escape)));
        assert!(!is_pointer_cancel_key(Some(Key::Enter)));
        assert!(!is_pointer_cancel_key(None));
    }

    #[test]
    fn only_navigation_keys_continue_to_a_native_first_responder() {
        for key_code in [123, 124, 125, 126, 115, 119, 116, 121] {
            assert!(is_native_command_key(key_code), "{key_code}");
        }
        // Tab, Return, keypad Enter, Escape, Space, Delete and letters stay with Core.
        for key_code in [48, 36, 76, 53, 49, 51, 0] {
            assert!(!is_native_command_key(key_code), "{key_code}");
        }
    }

    #[test]
    fn only_an_unmodified_return_reaches_the_default_button() {
        let none = KeyModifiers::default();
        assert!(is_default_button_key(36, none));
        for modifiers in [
            KeyModifiers {
                shift: true,
                ..none
            },
            KeyModifiers {
                control: true,
                ..none
            },
            KeyModifiers { alt: true, ..none },
            KeyModifiers { meta: true, ..none },
        ] {
            assert!(!is_default_button_key(36, modifiers), "{modifiers:?}");
        }
        // Keypad Enter, Escape, Space and Tab stay with Core alone.
        for key_code in [76, 53, 49, 48] {
            assert!(!is_default_button_key(key_code, none), "{key_code}");
        }
    }
}

#[cfg(test)]
mod accessibility_active_state_tests {
    use super::*;
    use elwindui_core::accessibility::{AccessibilityAction, AccessibilityRole};
    use elwindui_core::ui::{UIElementExt, VerticalLayout};

    #[test]
    #[ignore = "TreeHost is MainThreadOnly; run the accessibility_active_host_regression example"]
    fn inactive_host_clears_ax_semantics_and_rebuilds_on_reactivation() {
        let host = TreeHost::new();
        let root = VerticalLayout::new();
        root.set_accessibility_role(AccessibilityRole::Button);
        root.set_accessibility_label("inactive-host-test");
        let root_node: Rc<dyn UIElementExt> = root;
        host.set_tree(root_node);

        let id = host
            .ivars()
            .accessibility_runtime
            .snapshot()
            .roots
            .first()
            .expect("active semantic root")
            .id;
        assert_eq!(
            accessibility::children_for_host(&host, None).unwrap().len(),
            1
        );

        host.set_active(false);
        assert!(
            host.ivars()
                .accessibility_runtime
                .snapshot()
                .roots
                .is_empty()
        );
        assert_eq!(
            accessibility::children_for_host(&host, None).unwrap().len(),
            0
        );
        assert!(
            !host
                .ivars()
                .accessibility_runtime
                .dispatch_action(id, AccessibilityAction::Activate)
        );

        host.set_active(true);
        assert_eq!(host.ivars().accessibility_runtime.snapshot().roots.len(), 1);
    }
}

#[cfg(test)]
mod close_active_popup_slot_tests {
    use super::*;
    use std::cell::Cell;

    struct FakePopupSurfaceHandle {
        slot: Rc<RefCell<Option<Rc<dyn PopupSurfaceHandle>>>>,
        close_count: Rc<Cell<u32>>,
        reenter: bool,
    }

    impl PopupSurfaceHandle for FakePopupSurfaceHandle {
        fn close(&self) {
            // The real production contract this test exists to prove: by the time `close()` runs,
            // the slot has already been emptied by `close_active_popup_slot`'s own `take()` — a
            // reentrant call (this same handle's own `close()` calling back into
            // `close_active_popup_slot` on the *same* slot, mirroring a popup's own on_unmount
            // closing its owner Window again) must observe an empty slot and a `borrow_mut()` that
            // does not panic.
            assert!(
                self.slot.borrow().is_none(),
                "the slot must already be empty by the time PopupSurfaceHandle::close() runs"
            );
            self.close_count.set(self.close_count.get() + 1);
            if self.reenter {
                close_active_popup_slot(&self.slot);
            }
        }
    }

    /// T25 (Layer 2): a plain close — the slot holds a handle, `close_active_popup_slot` takes it
    /// (leaving the slot empty) before calling `close()`, and `close()` runs exactly once.
    #[test]
    fn close_active_popup_slot_takes_before_close_and_closes_exactly_once() {
        let slot: Rc<RefCell<Option<Rc<dyn PopupSurfaceHandle>>>> = Rc::new(RefCell::new(None));
        let close_count = Rc::new(Cell::new(0));
        let handle: Rc<dyn PopupSurfaceHandle> = Rc::new(FakePopupSurfaceHandle {
            slot: slot.clone(),
            close_count: close_count.clone(),
            reenter: false,
        });
        *slot.borrow_mut() = Some(handle);

        close_active_popup_slot(&slot);

        assert_eq!(close_count.get(), 1);
        assert!(slot.borrow().is_none());
    }

    /// T25 (Layer 2): an empty slot is a no-op — no panic, nothing closed.
    #[test]
    fn close_active_popup_slot_on_empty_slot_is_a_no_op() {
        let slot: Rc<RefCell<Option<Rc<dyn PopupSurfaceHandle>>>> = Rc::new(RefCell::new(None));
        close_active_popup_slot(&slot);
        assert!(slot.borrow().is_none());
    }

    /// T25 (Layer 2): reentrancy safety — `PopupSurfaceHandle::close()` itself calls back into
    /// `close_active_popup_slot` on the *same* slot (mirroring a popup's own on_unmount closing
    /// its owner Window, which closes the popup again via `Window::unmount_override` ->
    /// `close_active_popup`). Must not panic on a nested `RefCell` borrow, and the reentrant call
    /// must observe an already-empty slot (no second close).
    #[test]
    fn close_active_popup_slot_is_reentrancy_safe() {
        let slot: Rc<RefCell<Option<Rc<dyn PopupSurfaceHandle>>>> = Rc::new(RefCell::new(None));
        let close_count = Rc::new(Cell::new(0));
        let handle: Rc<dyn PopupSurfaceHandle> = Rc::new(FakePopupSurfaceHandle {
            slot: slot.clone(),
            close_count: close_count.clone(),
            reenter: true,
        });
        *slot.borrow_mut() = Some(handle);

        close_active_popup_slot(&slot);

        assert_eq!(
            close_count.get(),
            1,
            "the reentrant call must find the slot already empty and close nothing a second time"
        );
        assert!(slot.borrow().is_none());
    }
}

/// Computes the presentation frame size for a `TreeHost` with at least one unconstrained axis
/// (such as `InnerScrollView`'s document view).
///
/// The natural size of an unconstrained axis is the root's measured (desired) size, which includes
/// its outer margin; `arranged_width`/`arranged_height` excludes margin and would otherwise leave
/// the root's bottom/right extent outside `TreeHost.frame`, breaking AppKit `NSView::hitTest:` and
/// clipping the trailing margin from the scrollable document bounds (Issue #417). Constrained axes
/// preserve `frame_size` unchanged.
fn resolve_unconstrained_host_size(
    frame_size: objc2_foundation::NSSize,
    unconstrained: (bool, bool),
    measured: Option<elwindui_core::base::Size>,
    arranged_width: Option<f32>,
    arranged_height: Option<f32>,
) -> objc2_foundation::NSSize {
    let clamp_natural = |value: f64| {
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    };
    let new_width = if unconstrained.0 {
        let raw = measured
            .map(|size| size.width)
            .or(arranged_width)
            .unwrap_or(0.0) as f64;
        clamp_natural(raw)
    } else {
        frame_size.width
    };
    let new_height = if unconstrained.1 {
        let raw = measured
            .map(|size| size.height)
            .or(arranged_height)
            .unwrap_or(0.0) as f64;
        clamp_natural(raw)
    } else {
        frame_size.height
    };
    objc2_foundation::NSSize::new(new_width, new_height)
}

#[cfg(test)]
mod unconstrained_host_size_tests {
    use super::resolve_unconstrained_host_size;
    use elwindui_core::base::Size;
    use objc2_foundation::NSSize;

    #[test]
    fn unconstrained_axes_use_measured_size_including_margin() {
        let frame = NSSize::new(300.0, 120.0);
        // Root content 200x180 with margin 12.0 -> measured 224x204, arranged 200x180.
        let measured = Some(Size {
            width: 224.0,
            height: 204.0,
        });

        let vertical_only = resolve_unconstrained_host_size(
            frame,
            (false, true),
            measured,
            Some(200.0),
            Some(180.0),
        );
        assert_eq!(vertical_only, NSSize::new(300.0, 204.0));

        let horizontal_only = resolve_unconstrained_host_size(
            frame,
            (true, false),
            measured,
            Some(200.0),
            Some(180.0),
        );
        assert_eq!(horizontal_only, NSSize::new(224.0, 120.0));

        let both = resolve_unconstrained_host_size(
            frame,
            (true, true),
            measured,
            Some(200.0),
            Some(180.0),
        );
        assert_eq!(both, NSSize::new(224.0, 204.0));
    }

    #[test]
    fn missing_measured_size_falls_back_to_arranged_size_then_zero() {
        let frame = NSSize::new(300.0, 120.0);

        let fallback_arranged =
            resolve_unconstrained_host_size(frame, (true, true), None, Some(150.0), Some(260.0));
        assert_eq!(fallback_arranged, NSSize::new(150.0, 260.0));

        let fallback_zero = resolve_unconstrained_host_size(frame, (true, true), None, None, None);
        assert_eq!(fallback_zero, NSSize::new(0.0, 0.0));
    }

    #[test]
    fn non_finite_and_negative_natural_sizes_clamp_to_zero() {
        let frame = NSSize::new(300.0, 120.0);

        let nan_and_inf = resolve_unconstrained_host_size(
            frame,
            (true, true),
            Some(Size {
                width: f32::NAN,
                height: f32::INFINITY,
            }),
            Some(200.0),
            Some(180.0),
        );
        assert_eq!(nan_and_inf, NSSize::new(0.0, 0.0));

        let negative = resolve_unconstrained_host_size(
            frame,
            (true, true),
            Some(Size {
                width: -10.0,
                height: f32::NEG_INFINITY,
            }),
            None,
            None,
        );
        assert_eq!(negative, NSSize::new(0.0, 0.0));
    }

    #[test]
    fn constrained_axes_preserve_existing_frame_size() {
        let frame = NSSize::new(320.0, 240.0);
        let kept = resolve_unconstrained_host_size(
            frame,
            (false, false),
            Some(Size {
                width: 999.0,
                height: 888.0,
            }),
            Some(10.0),
            Some(20.0),
        );
        assert_eq!(kept, frame);
    }
}
