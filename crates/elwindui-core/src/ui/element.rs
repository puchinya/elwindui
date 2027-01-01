//! The root of the class hierarchy: [`UIElement`] itself, plus the two host-capability traits a
//! backend implements to service invalidation ([`RelayoutHost`]) and focus ([`FocusHost`]) requests
//! that bubble up from anywhere in the tree.
//!
//! Every other class in `crate::ui` ultimately `inherits = crate::ui::UIElement`, so this module is
//! declared first in `mod.rs` — see the ordering note there.

use super::*;

static NEXT_RENDER_GROUP_ID: AtomicU64 = AtomicU64::new(1);

/// The backend-agnostic handle to whatever native host (`elwindui-backend-appkit`'s `TreeHost`,
/// `elwindui-backend-winui3`'s `TreeHost`) currently owns a given tree — the thing
/// `UIElement::invalidate`/`invalidate_arrange`/`invalidate_measure` (see that trait) ultimately
/// call to ask for a fresh `layout_root`/RenderTree reconciliation pass. Declared here (not a raw
/// `Rc<dyn Fn()>`) so backends
/// provide an `impl RelayoutHost for XHost` the same way they already provide `impl
/// elwindui_core::ui::Button for ButtonImpl`/etc. — this crate's own established "shared trait in
/// core, impl per backend" convention (see this module's own doc comment on `TextArea`/`Button`/...
/// just below `NativeControl`). Each backend's own `impl` should wrap a *weak* handle back to its
/// host (see e.g. `elwindui-backend-appkit`'s `AppKitRelayoutHost`) — a strong one would create a
/// reference cycle, since the host itself holds the tree that (via `UIElement::invalidate_host`
/// on that tree's root) holds this `Rc<dyn RelayoutHost>` right back.
/// How much of the layout pipeline a change invalidates. Ordered weakest -> strongest
/// (`#[derive(PartialOrd, Ord)]` follows declaration order) so a host coalescing several
/// `request_relayout` calls within one runloop turn can just keep the `max` of what it's seen —
/// see e.g. `elwindui-backend-appkit`'s `AppKitRelayoutHost`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum InvalidationKind {
    /// Paint only: this element's `RenderGroup` commands must be re-recorded, but its measured
    /// and arranged geometry are still valid, so a host may skip re-running layout entirely
    /// (`layout_root`) and go straight to reconcile + replay. Nothing today produces this kind
    /// except `UIElement::invalidate_render` — see that method's own doc comment on why
    /// `invalidate()`'s many existing call sites are not simply retargeted to it.
    #[default]
    Render,
    /// Where this element sits changed, but not how big it wants to be.
    Arrange,
    /// This element's desired size may have changed.
    Measure,
}

/// Backend capability for scheduling layout and render work from a UI element.
///
/// Implementations should retain only a weak route back to their native host because the hosted
/// tree stores this trait object while the host owns the tree. A host may coalesce requests until
/// its next event-loop turn; interactive callers can use [`Self::flush_interactive_relayout`] when
/// they need the pending arrange to be realized before measuring geometry.
pub trait RelayoutHost {
    /// Requests a host pass for the dirty render group at the strongest required invalidation
    /// level.
    fn request_relayout(&self, dirty_group_id: u64, kind: InvalidationKind);

    /// Realizes a pending interactive arrange before returning when the backend can do so safely.
    /// Hosts that coalesce layout requests may keep the default no-op implementation. With nothing
    /// pending it does nothing, so a caller may flush before every read of arranged geometry.
    fn flush_interactive_relayout(&self) {}
}

/// Backend capability for delivering a coalesced frame to a hosted animation runtime. The
/// runtime is backend-neutral; this trait supplies only ownership and wake-up.
pub trait AnimationFrameHost {
    fn animation_runtime(&self) -> Rc<AnimationRuntime>;
    fn request_animation_frame(&self);
}

/// Backend-neutral coordinate conversion supplied by the native host that owns a Visual tree.
/// Screen coordinates use top-left/Y-down logical desktop units on every platform. Implementors
/// return `None` when native conversion is unavailable; callers must never estimate a result from
/// window decoration geometry.
pub trait CoordinateHost {
    /// Converts a hosted-tree root-relative point to normalized logical desktop coordinates.
    fn root_to_screen(&self, point: Point) -> Option<Point>;

    /// Converts normalized logical desktop coordinates to a hosted-tree root-relative point.
    fn screen_to_root(&self, point: Point) -> Option<Point>;
}

/// Backend-neutral cancellation capability installed by the native host that owns a Visual tree.
///
/// The capability lets common subtree teardown cancel an implicit pointer capture before the
/// captured element unmounts. Backend implementations also release their native capture when this
/// method reports a canceled gesture. Implementations must use weak back-links to their host.
pub trait PointerGestureHost {
    /// Cancels the active gesture only when its captured target belongs to `subtree`.
    ///
    /// Returns `true` when an active gesture was canceled and notified.
    fn cancel_pointer_gesture_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool;
}

/// The `FocusHost` counterpart to `RelayoutHost` — registered the same way (`UIElement::focus_host`
/// on a hosted tree's root, set by the host's own `set_tree`), discovered the same way
/// (`request_focus` walks `visual_parent` up to the root, mirroring `request_relayout`), and backed
/// by the same "wrap a weak handle back to the host" convention. `UIElementExt::focus()` is the
/// public entry point every element gets for free — see docs/design/runtime/input_focus_design.md.
pub trait FocusHost {
    /// Always requests `FocusState::Programmatic` — matching real WinUI3, where `Control.Focus()`'s
    /// public entry point only ever sets `Programmatic`; `Keyboard`/`Pointer` are set exclusively by
    /// the framework's own input handling (`KeyboardDispatcher`/a future click-to-focus wiring).
    /// Returns `false` if `target` cannot take focus (`FocusTracker::can_focus`: not a tab stop,
    /// or collapsed itself or under a collapsed ancestor). A host must check this before it moves
    /// native focus, so a refused request leaves the current Core and native focus unchanged;
    /// `UIElementExt::focus` already refuses such a target before reaching any host.
    fn request_focus(&self, target: &Rc<dyn UIElementExt>) -> bool;

    /// Clears focus only when the currently focused element belongs to `subtree`.
    fn clear_focus_in_subtree(&self, subtree: &Rc<dyn UIElementExt>) -> bool;

    /// Whether the hosted tree is presented. A nested host that is not (the page of a `TabView`
    /// tab that is not selected) is left out of the tab order, and its elements refuse focus.
    fn is_active(&self) -> bool {
        true
    }

    /// The tracker holding this host's own focus. Core uses it to keep a single focused element
    /// across the nested hosts of one window and to move focus into another host. `None` keeps
    /// this host out of both.
    fn focus_tracker(&self) -> Option<Rc<crate::focus::FocusTracker>> {
        None
    }

    /// Called after `Tab`/`Shift+Tab` moved Core focus to `target`, an element of this host: make
    /// the platform's keyboard focus follow it, then scroll it into view.
    fn follow_keyboard_focus(&self, _target: &Rc<dyn UIElementExt>) {}

    /// Called after a pointer press in another host of the window took platform keyboard focus and
    /// left Core focus on `target`, an element of this host. Takes platform focus back if `target`
    /// gets its keys through this host. A native control with keyboard focus of its own is left
    /// alone: the press ended its focus, and the platform may report that later.
    fn reclaim_keys(&self, _target: &Rc<dyn UIElementExt>) {}
}

/// The fields every `UIElement` carries (WinUI3's `FrameworkElement` base class, via composition
/// since Rust has no class inheritance — each concrete type embeds one of these and delegates
/// `UIElement::base`).
///
/// Every field here is interior-mutable (`Cell`/`RefCell`, matching `routed_handlers`/`parent`,
/// which already were) — every `create_xxx(...)` factory in this crate (and every hand-written
/// backend's `create_button`/etc.) builds its own `UIElement::construct()` internally, taking no
/// `base` parameter at all; `elwindui-codegen`'s generated code instead calls `set_margin`/
/// `set_horizontal_alignment`/`set_vertical_alignment`/`set_grid_cell` (and
/// `register_routed_handler`, already `Rc<RefCell<..>>`-based) through `&self` right after
/// construction, for whichever of these this specific use site actually specified. This is what
/// lets a native leaf (`Button`/`TextArea`/`TabView`, whose own `Type::new(..)` signature is fixed
/// by `elwindui-codegen`'s `Type::new(args)` calling convention) still have its use-site margin/
/// alignment applied, without threading them through every factory's constructor
/// argument list.
///
/// The common interface every element in the Visual tree implements — a backend's own
/// `NativeControlImpl`, `TextBlock`, `Shape`, `VerticalLayout`/`HorizontalLayout`, and
/// `Control` are all peers here, not variants of some enum.
/// New kinds (a future `Grid`, say) are added by implementing this trait; nothing here or in
/// `layout_root` needs to change.
///
/// `UIElement` is the root of the class hierarchy (docs/design/runtime/ui_tree_design.md) —
/// `#[elwindui_macros::class]`'s "root class mode" (no `inherits`): every method on the paired
/// `impl UIElement { .. }` below becomes a *default* method here, embedded body and all, so every
/// other `#[class(inherits = ..)]`-managed subclass inherits all of them for free via Rust's own
/// default-method dispatch — only `base` (synthesized by the macro; its concrete location differs
/// per implementor) is a genuinely required method.
///
/// The `#[dsl_prop(..)]` lines are this class's DSL-visible surface — the properties every element,
/// builtin or user-defined, picks up for free. They terminate the `__elwindui_shape_*!` forwarding
/// chain: a property no descendant declares ends up here, and anything this class doesn't declare
/// either becomes a `compile_error!` naming it (see `build_shape_macro`).
#[elwindui_macros::class(abstract_class)]
#[prop(margin: Option<f32>)]
#[prop(horizontal_alignment: Option<crate::layout::HorizontalAlignment>)]
#[prop(vertical_alignment: Option<crate::layout::VerticalAlignment>)]
#[prop(visibility: Option<crate::layout::Visibility>)]
#[prop(opacity: Option<f32>)]
#[prop(visual_transform: Option<crate::ui::VisualTransform>)]
#[prop(transform_origin: Option<crate::ui::UnitPoint>)]
#[prop(width: Option<f32>)]
#[prop(height: Option<f32>)]
#[prop(min_width: Option<f32>)]
#[prop(min_height: Option<f32>)]
#[prop(max_width: Option<f32>)]
#[prop(max_height: Option<f32>)]
#[prop(hit_test_visible: Option<bool>)]
#[prop(tab_stop: Option<bool>)]
#[prop(focus_order: Option<i32>)]
#[prop(accessibility_role: Option<crate::accessibility::AccessibilityRole>)]
#[prop(accessibility_label: Option<String>)]
#[prop(accessibility_value: Option<String>)]
#[prop(accessibility_hint: Option<String>)]
#[prop(accessibility_identifier: Option<String>)]
#[prop(accessibility_hidden: Option<bool>)]
#[prop(accessibility_children: Option<crate::accessibility::AccessibilityChildBehavior>)]
#[prop(on_accessibility_action: fn(crate::accessibility::AccessibilityAction))]
#[prop(routed, on_key_down: fn(crate::input::KeyEventArgs))]
#[prop(routed, on_key_up: fn(crate::input::KeyEventArgs))]
#[prop(routed, on_text_input: fn(crate::input::TextInputEventArgs))]
#[prop(routed, on_got_focus: fn())]
#[prop(routed, on_lost_focus: fn())]
#[prop(routed, on_pointer_pressed: fn(crate::input::PointerEventArgs))]
#[prop(routed, on_pointer_released: fn(crate::input::PointerEventArgs))]
#[prop(routed, on_pointer_moved: fn(crate::input::PointerEventArgs))]
#[prop(routed, on_pointer_canceled: fn(crate::input::PointerEventArgs))]
#[prop(routed, on_pointer_entered: fn(crate::input::PointerEventArgs))]
#[prop(routed, on_pointer_exited: fn(crate::input::PointerEventArgs))]
#[prop(routed, on_pointer_wheel_changed: fn(crate::input::PointerWheelEventArgs))]
#[prop(routed, on_tapped: fn(crate::input::TappedEventArgs))]
#[prop(routed, on_double_tapped: fn(crate::input::TappedEventArgs))]
#[prop(routed, on_right_tapped: fn(crate::input::TappedEventArgs))]
#[prop(context_menu: Option<std::rc::Rc<dyn crate::ui::MenuExt>>)]
#[prop(context_menu_presentation: crate::ui::ContextMenuPresentation)]
#[prop(context_popup: Option<crate::ui::ViewFactory>)]
#[prop(context_popup_backdrop: crate::ui::SurfaceBackdrop)]
pub struct UIElement {
    /// Stable identity of this Visual's retained RenderGroup. Never reused within a process.
    pub render_group_id: u64,
    /// Stable identity of this element in the Core semantic accessibility graph.
    pub accessibility_id: crate::accessibility::AccessibilityId,
    pub margin: Cell<f32>,
    pub presentation_margin: Cell<f32>,
    pub horizontal_alignment: Cell<HorizontalAlignment>,
    pub vertical_alignment: Cell<VerticalAlignment>,
    /// WinUI3's `UIElement.Visibility` — `Visible` (default) or `Collapsed`. See `Visibility`'s own
    /// doc comment for how `Collapsed` is handled by the layout/render/hit-test traversals.
    pub visibility: Cell<Visibility>,
    pub visual_participation: Cell<VisualParticipation>,
    /// Target opacity. The current presentation is retained separately so a hosted animation can
    /// advance it without changing the public target getter.
    pub opacity: Cell<f32>,
    pub presentation_opacity: Cell<f32>,
    pub transition_opacity: Cell<f32>,
    pub visual_transform: Cell<VisualTransform>,
    pub presentation_visual_transform: Cell<VisualTransform>,
    pub transition_visual_transform: Cell<VisualTransform>,
    /// Presentation-only translation driven by a structural layout reflow, in the parent's layout
    /// axes. Applied before the base/transition transform and zero whenever no reflow runs; see
    /// [`effective_local_presentation_transform`].
    pub(crate) layout_reflow_translation: Cell<crate::base::Vector>,
    pub transform_origin: Cell<UnitPoint>,
    /// WinUI3's `UIElement.IsHitTestVisible` — `true` (default) means normal hit-testing;
    /// `false` excludes this element *and its entire subtree* from `hit_test` while leaving
    /// rendering/layout untouched (unlike `Visibility::Collapsed`, which affects layout too). See
    /// `hit_test_at`'s own doc comment.
    pub hit_test_visible: Cell<bool>,
    /// WPF-compatible inherited `ClipToBounds` local value. `None` inherits from the Visual parent;
    /// the root's effective value is false.
    pub clip_to_bounds: Cell<Option<bool>>,
    /// WinUI3's `FrameworkElement.Width`/`Height`/`MinWidth`/`MinHeight`/`MaxWidth`/`MaxHeight` —
    /// `None` is WinUI3's `NaN` sentinel ("unset", i.e. auto-sized). Applied generically by
    /// `UIElement::measure`/`arrange` (`crate::layout::apply_size_constraints`), the same way
    /// margin/alignment already are.
    pub width: Cell<Option<f32>>,
    pub presentation_width: Cell<Option<f32>>,
    pub height: Cell<Option<f32>>,
    pub presentation_height: Cell<Option<f32>>,
    pub min_width: Cell<Option<f32>>,
    pub presentation_min_width: Cell<Option<f32>>,
    pub min_height: Cell<Option<f32>>,
    pub presentation_min_height: Cell<Option<f32>>,
    pub max_width: Cell<Option<f32>>,
    pub presentation_max_width: Cell<Option<f32>>,
    pub max_height: Cell<Option<f32>>,
    pub presentation_max_height: Cell<Option<f32>>,
    pub context_menu: RefCell<Option<Rc<dyn MenuExt>>>,
    pub context_menu_presentation: Cell<ContextMenuPresentation>,
    pub context_popup: RefCell<Option<ViewFactory>>,
    pub context_popup_backdrop: Cell<SurfaceBackdrop>,
    pub environment: RefCell<Option<crate::environment::EnvironmentContext>>,
    /// WinUI3's `UIElement.DesiredSize` — the result of the most recent `UIElement::measure` pass,
    /// `None` before the first one (or right after `invalidate_measure` — see that method's own doc
    /// comment) rather than some zero-value placeholder, so a reader can distinguish "not measured
    /// yet" from "measured to be zero-sized". Written only by `measure` itself — externally
    /// read-only (the `measured_size()` getter has no paired public setter).
    pub measured_size: Cell<Option<Size>>,
    /// WinUI3's `UIElement.ActualWidth`/`ActualHeight`/`ActualOffset` — the *result* of this
    /// element's own most recent `arrange` pass, not an input to it. All three are set by the
    /// element itself, from within its own `arrange` call (`arranged_offset` is *not* set by the
    /// parent — see `UIElement::arrange`'s own doc comment), and are `None` before the first
    /// `arrange` pass (or right after `invalidate_arrange`/`invalidate_measure`) rather than some
    /// zero-value placeholder.
    pub arranged_width: Cell<Option<f32>>,
    pub arranged_height: Cell<Option<f32>>,
    pub arranged_offset: Cell<Option<Point>>,
    /// Measure / Arrange validity and dirty-path state used to reuse layout results (WinUI's
    /// per-element layout flags). See `crate::ui::layout_cache`.
    pub(crate) layout_cache: LayoutCacheState,
    /// `#[routed]`-tagged callback fields (`on_click`, and any future one — see
    /// `docs/specs/dsl_spec.md` §12), keyed by field name. Each value is a
    /// `Box<dyn Fn(&T, &RoutedEventArgs)>` erased to `Box<dyn Any>` (`T` is that field's own
    /// payload type — `()` for `on_click`, `usize` for a hypothetical routed `on_select`, ...);
    /// generated call sites know `T` statically from the DSL declaration, so the downcast in
    /// `dispatch_routed` always succeeds (matching generated dynamic child ranges' type-erasure
    /// pattern).
    pub routed_handlers: RoutedHandlers,
    /// Generic, type-erased attached-property bag (docs/specs/dsl_spec.md §3の添付プロパティ), keyed
    /// by `(owner, field)` — e.g. `("Grid", "row")` — and populated right after construction from
    /// whatever `Owner::field: value` setters the DSL source wrote on this specific element
    /// (`elwindui-codegen`'s `plan_element`/`emit_construction`/`emit_attached_setters`). Absent for
    /// any element that didn't set a given `(owner, field)` — the owner's own reader (e.g.
    /// `Grid`'s `grid_cell_of`) supplies the default in that case, since only the owner knows
    /// its own attached fields' declared defaults. Harmless, unconsulted data on any element that
    /// isn't actually a child of the matching owner, exactly like WPF's own attached properties. A
    /// future attached-property owner needs no changes here at all — it just calls
    /// `set_attached`/`get_attached` with its own `(owner, field)` keys.
    pub attached: RefCell<HashMap<(&'static str, &'static str), Box<dyn Any>>>,
    /// The Logical-tree parent. `Weak` (not `Rc`) since its owner already owns its children;
    /// a strong back-reference would create a cycle nothing could ever drop. `None` for a root
    /// of whatever logical tree this element is currently part of (there's no
    /// `Weak<dyn UIElement>::new()` — an unsizing coercion needs a concrete `Sized` source — so
    /// this is `Option`-wrapped rather than a permanently-empty `Weak`).
    pub parent: RefCell<Option<Weak<dyn UIElementExt>>>,
    /// The parent in the rendered Visual tree.  This is deliberately independent from
    /// `parent`, which is the Logical-tree relationship maintained by
    /// `UIElementCollection`.
    pub visual_parent: RefCell<Option<Weak<dyn UIElementExt>>>,
    /// The Visual tree's actual child storage. Every
    /// `UIElement`'s `visual_children()` reads this generically (`UIElement`'s own default trait
    /// method), so no concrete type implements that method itself anymore. Empty (and never
    /// populated) for a leaf like `NativeControlImpl`/`Shape`/`TextBlock`. A container
    /// (`Layout`/`Control`/`Grid`) shares this same storage with its own
    /// `UIElementCollection` mutations update this collection, but direct Visual mutations do
    /// not alter the Logical tree.
    pub visual_collection: UIElementVisualCollection,
    /// Set only on whichever element a backend host currently owns as the root of a hosted tree
    /// (`elwindui-backend-appkit`'s `TreeHost::set_tree`/`elwindui-backend-winui3`'s
    /// `TreeHost::set_tree`) — `None` on every other element, including every one of that
    /// root's own descendants. `UIElement::invalidate`/`invalidate_arrange`/`invalidate_measure`
    /// (see that trait) reach this by walking `parent()` up to the root, not by reading this field
    /// on `self` directly. See `RelayoutHost`'s own doc comment for why this is a trait object
    /// rather than a raw closure.
    pub invalidate_host: RefCell<Option<Rc<dyn RelayoutHost>>>,
    /// The coordinate counterpart to `invalidate_host`, installed on a hosted tree's root by the
    /// backend and discovered through the Visual-parent chain.
    pub coordinate_host: RefCell<Option<Rc<dyn CoordinateHost>>>,
    /// Pointer-gesture cancellation counterpart to `coordinate_host`, installed only on a hosted
    /// root and discovered by descendants through the Visual-parent chain.
    pub pointer_gesture_host: RefCell<Option<Rc<dyn PointerGestureHost>>>,
    pub animation_frame_host: RefCell<Option<Rc<dyn AnimationFrameHost>>>,
    /// WinUI3's `Control.IsTabStop` — whether this element participates in `FocusTracker`'s tab
    /// order at all. `false` by default; a `NativeControl<H>`-backed leaf (`Button`/`TextArea`/
    /// `TabView`) sets this `true` in its own `new()` (mirrors `Button::new()`'s `on_click` wiring),
    /// and `#[focus(order: ..)]` forces it `true` on whatever field it's declared on
    /// (`elwindui-codegen`'s `emit_wiring`). See `UIElementExt::is_tab_stop`.
    pub tab_stop: Cell<bool>,
    /// `Tab` never stops inside this element: only the element itself can be in the tab order
    /// (WinUI's `TabNavigation="Once"`). Its content can still take focus from a pointer or from
    /// code; `Tab` then continues from this element. `false` by default.
    #[doc(hidden)]
    pub skips_descendant_tab_stops: Cell<bool>,
    /// WinUI3's `Control.TabIndex` — `None` (default) falls back to tree/declaration order, the
    /// same way an unset `TabIndex` does in real WinUI3. See `UIElementExt::focus_order`.
    pub focus_order: Cell<Option<i32>>,
    /// WinUI3's `Control.FocusState` — written only by `FocusTracker::set_focus`/`clear_focus`, read
    /// via `UIElementExt::focus_state`.
    pub focus_state: Cell<FocusState>,
    /// The `FocusHost` counterpart to `invalidate_host` — see that field's own doc comment and
    /// `FocusHost`'s own.
    pub focus_host: RefCell<Option<Rc<dyn FocusHost>>>,
    /// Roots of the nested hosted trees this element owns (a native `TabView`'s pages, a native
    /// `ScrollView`'s content). Focus only; see [`link_hosted_content`].
    pub(crate) hosted_content: RefCell<Vec<Weak<dyn UIElementExt>>>,
    /// The inverse of `hosted_content`, set on the root of a nested hosted tree.
    pub(crate) hosting_owner: RefCell<Option<Weak<dyn UIElementExt>>>,
    pub accessibility_role: Cell<Option<crate::accessibility::AccessibilityRole>>,
    pub accessibility_label: RefCell<Option<String>>,
    pub accessibility_value: RefCell<Option<String>>,
    pub accessibility_hint: RefCell<Option<String>>,
    pub accessibility_identifier: RefCell<Option<String>>,
    pub accessibility_hidden: Cell<bool>,
    pub accessibility_children: Cell<crate::accessibility::AccessibilityChildBehavior>,
    pub accessibility_action_handler:
        RefCell<Option<Box<dyn Fn(crate::accessibility::AccessibilityAction)>>>,
    /// Core-owned semantic state mirrored by backend control setters. Native widget state is never
    /// read by the accessibility runtime.
    pub intrinsic_accessibility_semantics:
        RefCell<Option<crate::accessibility::AccessibilitySemantics>>,
    pub accessibility_host: RefCell<Option<Rc<dyn crate::accessibility::AccessibilityHost>>>,
    /// `#[shortcut(...)]`-annotated fields declared on this element, registered here by
    /// `elwindui-codegen`'s generated `new()` — not yet reachable from any `ShortcutRegistry` (this
    /// element doesn't know which tree/window it'll end up hosted under yet). A host's own
    /// `set_tree` walks the whole freshly-set tree once and feeds every element's own
    /// `declared_shortcuts` into its `ShortcutRegistry` — see `crate::input::ShortcutDecl`'s own doc
    /// comment.
    pub declared_shortcuts: RefCell<Vec<crate::input::ShortcutDecl>>,
    /// Pre-unmount hooks registered on this element (invoked before descending into children; returns false to abort traversal).
    pub begin_unmount_hooks: RefCell<Vec<Box<dyn Fn() -> bool>>>,
    /// Mount hooks registered by deferred/template view construction.  They are invoked once when
    /// this element is first attached to a Visual parent, after the parent edge has been installed.
    /// Keeping this alongside the unmount hooks lets a ControlTemplate defer its `on_mount` block
    /// until its root is actually owned by the target control without adding a second template
    /// lifecycle or retaining a strong owner reference.
    pub mount_hooks: RefCell<Vec<Box<dyn Fn()>>>,
    /// Unmount hooks registered on this element (e.g. Component teardown closures).
    pub unmount_hooks: RefCell<Vec<Box<dyn Fn()>>>,
    /// The component that owns this element as a view `let` element (Issue #360). Such an element
    /// lives as long as its owner, not as long as the dynamic region it is currently placed in:
    /// tearing down that region detaches it instead of unmounting it, unless the owner itself is
    /// being unmounted in the same teardown.
    #[doc(hidden)]
    pub region_owner: RefCell<Option<Weak<dyn UIElementExt>>>,
}

impl std::fmt::Debug for UIElement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UIElement")
            .field("render_group_id", &self.render_group_id)
            .field("accessibility_id", &self.accessibility_id)
            .field("accessibility_role", &self.accessibility_role.get())
            .field("accessibility_hidden", &self.accessibility_hidden.get())
            .field("margin", &self.margin.get())
            .field("presentation_margin", &self.presentation_margin.get())
            .field("horizontal_alignment", &self.horizontal_alignment.get())
            .field("vertical_alignment", &self.vertical_alignment.get())
            .field("visibility", &self.visibility.get())
            .field("visual_participation", &self.visual_participation.get())
            .field("opacity", &self.opacity.get())
            .field("presentation_opacity", &self.presentation_opacity.get())
            .field("transition_opacity", &self.transition_opacity.get())
            .field("visual_transform", &self.visual_transform.get())
            .field(
                "presentation_visual_transform",
                &self.presentation_visual_transform.get(),
            )
            .field(
                "transition_visual_transform",
                &self.transition_visual_transform.get(),
            )
            .field(
                "layout_reflow_translation",
                &self.layout_reflow_translation.get(),
            )
            .field("transform_origin", &self.transform_origin.get())
            .field("hit_test_visible", &self.hit_test_visible.get())
            .field("clip_to_bounds", &self.clip_to_bounds.get())
            .field("width", &self.width.get())
            .field("presentation_width", &self.presentation_width.get())
            .field("height", &self.height.get())
            .field("presentation_height", &self.presentation_height.get())
            .field("min_width", &self.min_width.get())
            .field("presentation_min_width", &self.presentation_min_width.get())
            .field("min_height", &self.min_height.get())
            .field(
                "presentation_min_height",
                &self.presentation_min_height.get(),
            )
            .field("max_width", &self.max_width.get())
            .field("presentation_max_width", &self.presentation_max_width.get())
            .field("max_height", &self.max_height.get())
            .field(
                "presentation_max_height",
                &self.presentation_max_height.get(),
            )
            .field("measured_size", &self.measured_size.get())
            .field("arranged_width", &self.arranged_width.get())
            .field("arranged_height", &self.arranged_height.get())
            .field("arranged_offset", &self.arranged_offset.get())
            .field(
                "routed_handlers",
                &self.routed_handlers.borrow().keys().collect::<Vec<_>>(),
            )
            .field(
                "attached_keys",
                &self.attached.borrow().keys().cloned().collect::<Vec<_>>(),
            )
            .field(
                "has_parent",
                &self.parent.borrow().as_ref().is_some_and(
                    |p: &std::rc::Weak<dyn UIElementExt>| {
                        let parent: Option<Rc<dyn UIElementExt>> = p.upgrade();
                        parent.is_some()
                    },
                ),
            )
            .field(
                "has_visual_parent",
                &self.visual_parent.borrow().as_ref().is_some_and(
                    |p: &std::rc::Weak<dyn UIElementExt>| {
                        let parent: Option<Rc<dyn UIElementExt>> = p.upgrade();
                        parent.is_some()
                    },
                ),
            )
            .field("visual_children_len", &self.visual_collection.len())
            .field("invalidate_host", &self.invalidate_host.borrow().is_some())
            .field("coordinate_host", &self.coordinate_host.borrow().is_some())
            .field(
                "animation_frame_host",
                &self.animation_frame_host.borrow().is_some(),
            )
            .field("tab_stop", &self.tab_stop.get())
            .field("focus_order", &self.focus_order.get())
            .field("focus_state", &self.focus_state.get())
            .field("focus_host", &self.focus_host.borrow().is_some())
            .finish()
    }
}

/// The type every widget wrapper wanting `#[routed]` support (not just `UIElement`, which
/// every `UIElement` already carries one of — a hand-written builtin like
/// `elwindui-builtins::appkit::Button` needs its *own* copy too, registered into at its own
/// construction time and later shared into the `NativeControlImpl` wrapping it, since that wrapper
/// doesn't exist yet when the widget itself is constructed and wired — see
/// `elwindui-codegen`'s `into_node_if_needed`) stores its handlers as.
pub type RoutedHandlers = Rc<RefCell<HashMap<&'static str, Vec<Box<dyn Any>>>>>;

/// Shared registration logic for anything holding a [`RoutedHandlers`] — `UIElement`'s own
/// `register_routed_handler` method delegates here, and any widget wrapper exposing its own
/// `register_routed_handler` (see this module's own doc comment) should too, rather than
/// reimplementing the erasure.
pub fn register_routed_handler<T: 'static>(
    handlers: &RoutedHandlers,
    name: &'static str,
    handler: Box<dyn Fn(&T, &RoutedEventArgs)>,
) {
    handlers
        .borrow_mut()
        .entry(name)
        .or_default()
        .push(Box::new(handler));
}

/// A routed handler that also runs for events an earlier handler already marked handled —
/// WinUI3's `UIElement.AddHandler(event, handler, handledEventsToo: true)`. Stored in the same
/// [`RoutedHandlers`] map as ordinary handlers, distinguished by this wrapper type.
pub struct HandledEventsTooHandler<T: 'static>(pub Box<dyn Fn(&T, &RoutedEventArgs)>);

/// Registers a [`HandledEventsTooHandler`]. Ordering with ordinary handlers on the same element
/// follows registration order; bubbling continues past a handled event only to reach handlers of
/// this kind.
pub fn register_routed_handler_handled_too<T: 'static>(
    handlers: &RoutedHandlers,
    name: &'static str,
    handler: Box<dyn Fn(&T, &RoutedEventArgs)>,
) {
    handlers
        .borrow_mut()
        .entry(name)
        .or_default()
        .push(Box::new(HandledEventsTooHandler(handler)));
}

#[elwindui_macros::class]
impl UIElement {
    fn construct() -> Self {
        UIElement {
            render_group_id: NEXT_RENDER_GROUP_ID.fetch_add(1, Ordering::Relaxed),
            accessibility_id: crate::accessibility::AccessibilityId::new(),
            margin: Cell::new(0.0),
            presentation_margin: Cell::new(0.0),
            horizontal_alignment: Cell::new(HorizontalAlignment::Stretch),
            vertical_alignment: Cell::new(VerticalAlignment::Stretch),
            visibility: Cell::new(Visibility::Visible),
            visual_participation: Cell::new(VisualParticipation::Active),
            opacity: Cell::new(1.0),
            presentation_opacity: Cell::new(1.0),
            transition_opacity: Cell::new(1.0),
            visual_transform: Cell::new(VisualTransform::IDENTITY),
            presentation_visual_transform: Cell::new(VisualTransform::IDENTITY),
            transition_visual_transform: Cell::new(VisualTransform::IDENTITY),
            layout_reflow_translation: Cell::new(crate::base::Vector::default()),
            transform_origin: Cell::new(UnitPoint::CENTER),
            hit_test_visible: Cell::new(true),
            clip_to_bounds: Cell::new(None),
            width: Cell::new(None),
            presentation_width: Cell::new(None),
            height: Cell::new(None),
            presentation_height: Cell::new(None),
            min_width: Cell::new(None),
            presentation_min_width: Cell::new(None),
            min_height: Cell::new(None),
            presentation_min_height: Cell::new(None),
            max_width: Cell::new(None),
            presentation_max_width: Cell::new(None),
            max_height: Cell::new(None),
            presentation_max_height: Cell::new(None),
            measured_size: Cell::new(None),
            arranged_width: Cell::new(None),
            arranged_height: Cell::new(None),
            arranged_offset: Cell::new(None),
            layout_cache: LayoutCacheState::default(),
            routed_handlers: Rc::new(RefCell::new(HashMap::new())),
            attached: RefCell::new(HashMap::new()),
            parent: RefCell::new(None),
            visual_parent: RefCell::new(None),
            visual_collection: UIElementVisualCollection::new(__self_weak.clone()),
            invalidate_host: RefCell::new(None),
            coordinate_host: RefCell::new(None),
            pointer_gesture_host: RefCell::new(None),
            animation_frame_host: RefCell::new(None),
            tab_stop: Cell::new(false),
            skips_descendant_tab_stops: Cell::new(false),
            focus_order: Cell::new(None),
            focus_state: Cell::new(FocusState::Unfocused),
            focus_host: RefCell::new(None),
            hosted_content: RefCell::new(Vec::new()),
            hosting_owner: RefCell::new(None),
            accessibility_role: Cell::new(None),
            accessibility_label: RefCell::new(None),
            accessibility_value: RefCell::new(None),
            accessibility_hint: RefCell::new(None),
            accessibility_identifier: RefCell::new(None),
            accessibility_hidden: Cell::new(false),
            accessibility_children: Cell::new(
                crate::accessibility::AccessibilityChildBehavior::Automatic,
            ),
            accessibility_action_handler: RefCell::new(None),
            intrinsic_accessibility_semantics: RefCell::new(None),
            accessibility_host: RefCell::new(None),
            declared_shortcuts: RefCell::new(Vec::new()),
            context_menu: RefCell::new(None),
            context_menu_presentation: Cell::new(ContextMenuPresentation::Native),
            context_popup: RefCell::new(None),
            context_popup_backdrop: Cell::new(SurfaceBackdrop::System),
            environment: RefCell::new(None),
            begin_unmount_hooks: RefCell::new(Vec::new()),
            mount_hooks: RefCell::new(Vec::new()),
            unmount_hooks: RefCell::new(Vec::new()),
            region_owner: RefCell::new(None),
        }
    }

    fn margin(&self) -> f32 {
        self.as_ui_element().margin.get()
    }
    #[doc(hidden)]
    fn presentation_margin(&self) -> f32 {
        self.as_ui_element().presentation_margin.get()
    }
    fn horizontal_alignment(&self) -> HorizontalAlignment {
        self.as_ui_element().horizontal_alignment.get()
    }
    fn vertical_alignment(&self) -> VerticalAlignment {
        self.as_ui_element().vertical_alignment.get()
    }
    /// WinUI3's `UIElement.Visibility` — see `Visibility`'s own doc comment.
    fn visibility(&self) -> Visibility {
        self.as_ui_element().visibility.get()
    }
    /// Returns whether this node is still an active logical Visual or is retained only for exit
    /// rendering. Exiting nodes are never eligible for layout or input.
    fn visual_participation(&self) -> VisualParticipation {
        self.as_ui_element().visual_participation.get()
    }
    fn opacity(&self) -> f32 {
        self.as_ui_element().opacity.get()
    }
    fn visual_transform(&self) -> VisualTransform {
        self.as_ui_element().visual_transform.get()
    }
    fn transform_origin(&self) -> UnitPoint {
        self.as_ui_element().transform_origin.get()
    }
    fn presentation_opacity(&self) -> f32 {
        let base = self.as_ui_element();
        base.presentation_opacity.get() * base.transition_opacity.get()
    }
    fn presentation_visual_transform(&self) -> VisualTransform {
        let base = self.as_ui_element();
        compose_visual_transform(
            base.presentation_visual_transform.get(),
            base.transition_visual_transform.get(),
        )
    }
    /// The single source of truth for whether this element takes part in measure/arrange/
    /// rendering/hit-testing at all. Every one of `measure`/`arrange`/`build_render_group`/
    /// `reconcile_render_group`/`hit_test_at` must call this rather than re-checking
    /// `visibility()` directly — a child skipped here is a child `build_render_group`/
    /// `reconcile_render_group` never push into `RenderGroup.children` at all, so a second,
    /// independently-written condition anywhere else in that walk would silently desync
    /// `RenderTree::group_paths`' child indices from `RenderGroup`'s own dense `children`.
    ///
    /// Currently equivalent to `visibility() == Visibility::Visible`, but kept as its own method
    /// (rather than inlining that comparison at each call site) so a future container-level
    /// participation signal — e.g. a hosted tree being temporarily deactivated by its own
    /// `TreeHost` (docs/design/runtime/ui_tree_design.md) — has exactly one
    /// place to fold in, without hunting down every call site again. As of this writing no such
    /// second signal exists in this crate: TabView/ScrollView content lives in its own separately
    /// hosted tree rather than as `visual_children()` of the tab strip, so a hosted tree simply
    /// isn't laid out at all while its host is inactive, and nothing here needs to model that.
    fn participates_in_layout(&self) -> bool {
        self.visibility() == Visibility::Visible
            && self.visual_participation() == VisualParticipation::Active
    }
    /// Exiting nodes retain their last arranged geometry and remain renderable until their
    /// transition completion calls [`finish_exit`].
    #[doc(hidden)]
    fn participates_in_render(&self) -> bool {
        self.visibility() == Visibility::Visible
            && matches!(
                self.visual_participation(),
                VisualParticipation::Active | VisualParticipation::Exiting
            )
    }
    /// WinUI3's `UIElement.IsHitTestVisible` — see `UIElement::hit_test_visible`'s own doc comment.
    fn hit_test_visible(&self) -> bool {
        self.as_ui_element().hit_test_visible.get()
    }
    fn render_group_id(&self) -> u64 {
        self.as_ui_element().render_group_id
    }
    /// WPF's inherited `ClipToBounds`; the root defaults to false.
    fn clip_to_bounds(&self) -> bool {
        if let Some(value) = self.as_ui_element().clip_to_bounds.get() {
            value
        } else {
            self.visual_parent()
                .is_some_and(|parent| parent.clip_to_bounds())
        }
    }
    /// WinUI3's `FrameworkElement.Width`/`Height`/`MinWidth`/`MinHeight`/`MaxWidth`/`MaxHeight` —
    /// see `UIElement`'s own doc comment for these six fields.
    fn width(&self) -> Option<f32> {
        self.as_ui_element().width.get()
    }
    fn height(&self) -> Option<f32> {
        self.as_ui_element().height.get()
    }
    fn min_width(&self) -> Option<f32> {
        self.as_ui_element().min_width.get()
    }
    fn min_height(&self) -> Option<f32> {
        self.as_ui_element().min_height.get()
    }
    fn max_width(&self) -> Option<f32> {
        self.as_ui_element().max_width.get()
    }
    fn max_height(&self) -> Option<f32> {
        self.as_ui_element().max_height.get()
    }
    /// The explicit width layout applies. An element whose parent alone decides its width overrides
    /// this to ignore one.
    #[doc(hidden)]
    #[overridable]
    fn presentation_width(&self) -> Option<f32> {
        self.as_ui_element().presentation_width.get()
    }
    #[doc(hidden)]
    fn presentation_height(&self) -> Option<f32> {
        self.as_ui_element().presentation_height.get()
    }
    #[doc(hidden)]
    fn presentation_min_width(&self) -> Option<f32> {
        self.as_ui_element().presentation_min_width.get()
    }
    #[doc(hidden)]
    fn presentation_min_height(&self) -> Option<f32> {
        self.as_ui_element().presentation_min_height.get()
    }
    #[doc(hidden)]
    fn presentation_max_width(&self) -> Option<f32> {
        self.as_ui_element().presentation_max_width.get()
    }
    #[doc(hidden)]
    fn presentation_max_height(&self) -> Option<f32> {
        self.as_ui_element().presentation_max_height.get()
    }
    /// WinUI3's `UIElement.DesiredSize` — the result of the most recent `measure` pass, or `None`
    /// if it hasn't run since construction or the last `invalidate_measure`. See
    /// `UIElement::measured_size`'s own doc comment.
    fn measured_size(&self) -> Option<Size> {
        self.as_ui_element().measured_size.get()
    }
    /// WinUI3's `UIElement.ActualWidth`/`ActualHeight`/`ActualOffset` — the result of the most
    /// recent `arrange` pass, or `None` if it hasn't run since construction or the last
    /// `invalidate_arrange`/`invalidate_measure`. See `UIElement`'s own doc comment.
    fn arranged_width(&self) -> Option<f32> {
        self.as_ui_element().arranged_width.get()
    }
    fn arranged_height(&self) -> Option<f32> {
        self.as_ui_element().arranged_height.get()
    }
    fn arranged_offset(&self) -> Option<Point> {
        self.as_ui_element().arranged_offset.get()
    }
    /// Post-construction setters (docs/design/runtime/ui_tree_design.md) for every field this trait
    /// already exposes a getter for — declared here (not just as `UIElement`'s own inherent
    /// methods) so they're reachable generically through `dyn UIElement`/any bound on this trait,
    /// not only through the concrete backing struct.
    fn set_margin(&self, margin: f32) {
        let base = self.as_ui_element();
        base.margin.set(margin);
        let transaction = current_transaction();
        if transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
            .is_some_and(|animation| {
                schedule_scalar_animation(
                    base,
                    AnimationChannel::Margin,
                    margin,
                    animation,
                    InvalidationKind::Measure,
                    apply_margin,
                )
            })
        {
            return;
        }
        base.presentation_margin.set(margin);
        self.invalidate_measure();
    }
    fn set_horizontal_alignment(&self, alignment: HorizontalAlignment) {
        self.as_ui_element().horizontal_alignment.set(alignment);
        self.invalidate_arrange();
    }
    fn set_vertical_alignment(&self, alignment: VerticalAlignment) {
        self.as_ui_element().vertical_alignment.set(alignment);
        self.invalidate_arrange();
    }
    fn set_visibility(&self, visibility: Visibility) {
        let base = self.as_ui_element();
        let perf_trace = std::env::var_os("ELWINDUI_PERF_TRACE").is_some();
        if perf_trace {
            eprintln!("[perf] visibility_writer method=entered effective_value={visibility:?}");
        }
        if base.visibility.get() == visibility {
            if perf_trace {
                eprintln!(
                    "[perf] visibility_writer effective_changed=false actual_invalidate=false"
                );
            }
            return;
        }
        base.visibility.set(visibility);
        record_layout_reflow_intent(base);
        self.invalidate_measure();
        if perf_trace {
            eprintln!("[perf] visibility_writer effective_changed=true actual_invalidate=true");
        }
        self.request_accessibility_update();
    }
    fn set_opacity(&self, opacity: f32) {
        assert!(opacity.is_finite(), "UIElement opacity must be finite");
        let base = self.as_ui_element();
        base.opacity.set(opacity);
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_scalar_animation(
                base,
                AnimationChannel::Opacity,
                opacity,
                animation,
                InvalidationKind::Render,
                apply_opacity,
            ) {
                return;
            }
        }
        base.presentation_opacity.set(opacity);
        self.invalidate_render();
    }
    fn set_visual_transform(&self, transform: VisualTransform) {
        let base = self.as_ui_element();
        base.visual_transform.set(transform);
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_transform_animation(base, transform, animation) {
                return;
            }
        }
        base.presentation_visual_transform.set(transform);
        self.invalidate_render();
    }
    fn set_transform_origin(&self, origin: UnitPoint) {
        let base = self.as_ui_element();
        base.transform_origin.set(origin);
        self.invalidate_render();
    }
    /// See `UIElement::hit_test_visible`'s own doc comment. Hit-testing only — no layout/render
    /// effect, so unlike most other setters here this doesn't invalidate anything.
    fn set_hit_test_visible(&self, hit_test_visible: bool) {
        self.as_ui_element().hit_test_visible.set(hit_test_visible);
    }
    fn set_clip_to_bounds(&self, value: Option<bool>) {
        self.as_ui_element().clip_to_bounds.set(value);
        self.invalidate_arrange();
    }
    // `Option<f32>`-typed at the `#[class]` declaration (an unset value means "let
    // natural sizing decide"), but taking the plain, unwrapped `f32` here — matching every other
    // deferred `Option<T>`-declared common property's own setter (`set_margin(&self, margin: f32)`
    // above, `set_enabled(&self, enabled: bool)` on `Button`/`MenuItem`, ...): "unset" is expressed
    // purely by never calling the setter at all (the constructed default, `None`, stays in place),
    // never by an explicit `None` argument — no DSL syntax spells that anyway. Keeping every
    // deferred common property on this one shared convention lets `elwindui-codegen`'s generic,
    // field-name-agnostic setter emission (`build_component_args`/`build_component_setters`/
    // `build_component_optional_setters`) apply to all of them uniformly, with no per-field
    // Option-wrapping decision needed anywhere in codegen.
    fn set_width(&self, width: f32) {
        let base = self.as_ui_element();
        base.width.set(Some(width));
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_scalar_animation(
                base,
                AnimationChannel::Width,
                width,
                animation,
                InvalidationKind::Measure,
                apply_width,
            ) {
                return;
            }
        }
        base.presentation_width.set(Some(width));
        self.invalidate_measure();
    }
    fn set_height(&self, height: f32) {
        let base = self.as_ui_element();
        base.height.set(Some(height));
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_scalar_animation(
                base,
                AnimationChannel::Height,
                height,
                animation,
                InvalidationKind::Measure,
                apply_height,
            ) {
                return;
            }
        }
        base.presentation_height.set(Some(height));
        self.invalidate_measure();
    }
    fn set_min_width(&self, min_width: f32) {
        let base = self.as_ui_element();
        base.min_width.set(Some(min_width));
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_scalar_animation(
                base,
                AnimationChannel::MinWidth,
                min_width,
                animation,
                InvalidationKind::Measure,
                apply_min_width,
            ) {
                return;
            }
        }
        base.presentation_min_width.set(Some(min_width));
        self.invalidate_measure();
    }
    fn set_min_height(&self, min_height: f32) {
        let base = self.as_ui_element();
        base.min_height.set(Some(min_height));
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_scalar_animation(
                base,
                AnimationChannel::MinHeight,
                min_height,
                animation,
                InvalidationKind::Measure,
                apply_min_height,
            ) {
                return;
            }
        }
        base.presentation_min_height.set(Some(min_height));
        self.invalidate_measure();
    }
    fn set_max_width(&self, max_width: f32) {
        let base = self.as_ui_element();
        base.max_width.set(Some(max_width));
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_scalar_animation(
                base,
                AnimationChannel::MaxWidth,
                max_width,
                animation,
                InvalidationKind::Measure,
                apply_max_width,
            ) {
                return;
            }
        }
        base.presentation_max_width.set(Some(max_width));
        self.invalidate_measure();
    }
    fn set_max_height(&self, max_height: f32) {
        let base = self.as_ui_element();
        base.max_height.set(Some(max_height));
        let transaction = current_transaction();
        if let Some(animation) = transaction
            .animation
            .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        {
            if schedule_scalar_animation(
                base,
                AnimationChannel::MaxHeight,
                max_height,
                animation,
                InvalidationKind::Measure,
                apply_max_height,
            ) {
                return;
            }
        }
        base.presentation_max_height.set(Some(max_height));
        self.invalidate_measure();
    }
    fn context_menu(&self) -> Option<Rc<dyn MenuExt>> {
        self.as_ui_element().context_menu.borrow().clone()
    }
    fn set_context_menu(&self, menu: Option<Rc<dyn MenuExt>>) {
        *self.as_ui_element().context_menu.borrow_mut() = menu;
    }
    fn context_menu_presentation(&self) -> ContextMenuPresentation {
        self.as_ui_element().context_menu_presentation.get()
    }
    fn set_context_menu_presentation(&self, presentation: ContextMenuPresentation) {
        self.as_ui_element()
            .context_menu_presentation
            .set(presentation);
    }
    fn context_popup(&self) -> Option<ViewFactory> {
        self.as_ui_element().context_popup.borrow().clone()
    }
    fn set_context_popup(&self, popup: Option<ViewFactory>) {
        *self.as_ui_element().context_popup.borrow_mut() = popup;
    }
    fn context_popup_backdrop(&self) -> SurfaceBackdrop {
        self.as_ui_element().context_popup_backdrop.get()
    }
    fn set_context_popup_backdrop(&self, backdrop: SurfaceBackdrop) {
        self.as_ui_element().context_popup_backdrop.set(backdrop);
    }
    fn environment_context(&self) -> Option<crate::environment::EnvironmentContext> {
        self.as_ui_element().environment.borrow().clone()
    }
    fn set_environment_context(&self, env: crate::environment::EnvironmentContext) {
        *self.as_ui_element().environment.borrow_mut() = Some(env);
        // Environment values are inherited by the whole subtree. Mark cached layout stale without
        // scheduling a pass: this runs during construction and popup preparation, and the caller
        // that attaches or measures the subtree already schedules the pass it needs.
        crate::ui::layout_cache::mark_subtree_stale(self.as_ui_element());
    }
    fn effective_environment(&self) -> crate::environment::EnvironmentContext {
        if let Some(env) = self.as_ui_element().environment.borrow().as_ref() {
            return env.clone();
        }
        if let Some(parent) = self.visual_parent() {
            return parent.effective_environment();
        }
        if let Some(logical_parent) = self.parent() {
            return logical_parent.effective_environment();
        }
        crate::environment::EnvironmentContext::root()
    }
    /// The parent in the Logical tree. `UIElementCollection` owns this relationship.
    fn parent(&self) -> Option<Rc<dyn UIElementExt>> {
        self.as_ui_element()
            .parent
            .borrow()
            .as_ref()
            .and_then(|p| p.upgrade())
    }
    /// WinUI3's `VisualTreeHelper.GetParent` — the parent in the rendered Visual tree.
    fn visual_parent(&self) -> Option<Rc<dyn UIElementExt>> {
        self.as_ui_element()
            .visual_parent
            .borrow()
            .as_ref()
            .and_then(|p| p.upgrade())
    }
    /// This element's own children in the **Visual tree** (WinUI3's own Visual-tree children,
    /// docs/design/runtime/ui_tree_design.md) — the only tree any code ever actually walks (there is no
    /// separate, generically-traversable Logical tree data structure; some components merely *have*
    /// Logical-tree-shaped children of their own — see `UIElementCollection`). A default method,
    /// not overridden by any concrete type: it reads `self.as_ui_element().visual_children` directly, which
    /// is empty for a leaf like `NativeControlImpl`/`TextBlock`/`Shape` and populated for a
    /// container (`Layout`/`Control`/`Grid`) via that same `UIElement`'s
    /// `UIElementCollection` updates. Returns an owned `Vec` (each
    /// `Rc<dyn UIElement>` cheaply cloned, a refcount bump), not `&[..]`: the underlying storage is
    /// `RefCell`-backed (mutable at any time via `UIElementCollection`'s `add`/`remove`/etc.), and a
    /// `std::cell::Ref` guard can't be smuggled out through a bare reference tied to `&self`.
    #[overridable]
    fn visual_children(&self) -> Vec<Rc<dyn UIElementExt>> {
        self.as_ui_element().visual_collection.to_vec()
    }
    /// Returns the public logical/projected children of a private Control template, when this
    /// element owns one. `None` means that ordinary Visual-tree traversal remains authoritative;
    /// `Some` is an explicit Core ownership boundary used by accessibility Automatic traversal.
    #[doc(hidden)]
    #[overridable]
    fn __accessibility_template_children(&self) -> Option<Vec<Rc<dyn UIElementExt>>> {
        None
    }
    /// WinUI3's `GetType().Name` (via `.NET` reflection), commonly paired with `VisualTreeHelper`
    /// when dumping/debugging a tree — see `crate::visual_tree`. A default method, not overridden by
    /// any concrete type: `std::any::type_name::<Self>()` is monomorphized per implementor, so this
    /// resolves to the real concrete type (`ButtonImpl`/`TextBlock`/...) even when called through
    /// `dyn UIElement`.
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
    /// This element's own desired size, given `available` (margin already excluded by the caller,
    /// WinUI3's `MeasureOverride`) — measures/positions any children itself (calling
    /// `child.measure(..)`/reading `child.measured_size()`), rather than being handed a
    /// pre-computed array. Defaults to taking no space at all — every concrete leaf/container
    /// overrides this with real logic; nothing currently relies on this default actually being
    /// invoked.
    #[overridable]
    fn measure_override(&self, _available: Size) -> Size {
        Size {
            width: 0.0,
            height: 0.0,
        }
    }
    /// Attempts to apply this element's template before a participating measure pass.
    ///
    /// Ordinary elements have no template and return `false`. `Control` overrides this virtual
    /// method with its Core-owned typed-template application state machine.
    #[overridable]
    fn apply_template(&self) -> bool {
        false
    }
    /// Arranges this element's own children (in this element's own local coordinate space), given
    /// the final size this element itself was assigned (WinUI3's `ArrangeOverride`) — calls
    /// `child.arrange(..)` itself for each child it has, rather than returning a rect list for a
    /// caller to apply. Returns the size actually used (WinUI3 allows this to differ slightly from
    /// `final_size`; the default and every override here just echo it back unchanged). Defaults to
    /// doing nothing (no children) — see `measure_override`'s own doc comment.
    #[overridable]
    fn arrange_override(&self, final_size: Size) -> Size {
        final_size
    }
    /// Records this element's own local drawing commands. Pure layout containers use the default
    /// no-op implementation; children are rendered by the visual-tree walker.
    #[overridable]
    fn render(&self, _context: &mut RenderContext<'_>) {}
    /// WinUI3/WPF's "an element with no `Background`/`Fill` isn't itself hit-testable" rule
    /// (`hit_test_at`'s own doc comment) — whether *this element's own bounds* (not its children's)
    /// should be considered a hit-test candidate. Defaults to `true` (every leaf-like element —
    /// `NativeControl`/`TextBlock` — represents real content). `Layout`/`Control` (no background
    /// concept at all) override this to `false`; `Shape` overrides it to
    /// whether `fill`/`stroke` is actually set. This is independent of `hit_test_visible`, which
    /// excludes the whole subtree unconditionally.
    #[overridable]
    fn hit_test_content(&self) -> bool {
        true
    }
    /// `Some(&self.handle)` (the raw native handle itself, erased to `&dyn Any`) for a backend's own
    /// `NativeControlImpl { handle: AnyView, .. }` and for any type that composes one as its own
    /// `base` field (docs/design/runtime/ui_tree_design.md — e.g. a backend's `ButtonImpl { base:
    /// NativeControlImpl, .. }` overrides this to return `Some(&self.base.handle)`); `None` for every
    /// other `UIElement` (the default). `collect_render_items<H>` downcasts this directly to `H`
    /// (`downcast_ref::<H>()`), not to any `elwindui-core`-defined wrapper struct — measuring/placing
    /// a native handle is entirely backend-specific, so `elwindui_core::ui::NativeControl` (the
    /// marker trait every real native leaf implements) doesn't define one; see that trait's own doc
    /// comment.
    #[overridable]
    fn try_as_native_control(&self) -> Option<&dyn Any> {
        None
    }
    /// Returns the built-in semantic description for this element, if it has one.
    #[overridable]
    fn accessibility_intrinsic_semantics(
        &self,
    ) -> Option<crate::accessibility::AccessibilitySemantics> {
        None
    }
    /// The semantics of items this element shows that are no `UIElement`s themselves. They become
    /// its first semantic children (docs/design/runtime/accessibility_design.md).
    #[doc(hidden)]
    #[overridable]
    fn __accessibility_owned_nodes(&self) -> Vec<crate::accessibility::AccessibilityOwnedNode> {
        Vec::new()
    }
    /// Performs an action one of [`Self::__accessibility_owned_nodes`] offers.
    #[doc(hidden)]
    #[overridable]
    fn __perform_owned_accessibility_action(
        &self,
        _id: crate::accessibility::AccessibilityId,
        _action: crate::accessibility::AccessibilityAction,
    ) -> bool {
        false
    }
    /// Performs a Core-owned accessibility action. Backends must not invoke native controls as a
    /// fallback: an unhandled action is offered to the ordinary user callback exactly once.
    #[overridable]
    fn perform_accessibility_action(
        &self,
        _action: crate::accessibility::AccessibilityAction,
    ) -> bool {
        false
    }
    fn accessibility_id(&self) -> crate::accessibility::AccessibilityId {
        self.as_ui_element().accessibility_id
    }
    fn accessibility_hidden(&self) -> bool {
        self.as_ui_element().accessibility_hidden.get()
    }
    fn accessibility_semantics(&self) -> Option<crate::accessibility::AccessibilitySemantics> {
        let base = self.as_ui_element();
        let explicit_role = base.accessibility_role.get();
        let mut semantics = self
            .accessibility_intrinsic_semantics()
            .or_else(|| base.intrinsic_accessibility_semantics.borrow().clone());
        if semantics.is_none() && explicit_role.is_none() {
            return None;
        }
        let semantics = semantics.get_or_insert_with(|| {
            crate::accessibility::AccessibilitySemantics::new(
                explicit_role.expect("role was checked above"),
            )
        });
        if let Some(role) = explicit_role {
            semantics.role = role;
        }
        if let Some(label) = base.accessibility_label.borrow().clone() {
            semantics.label = Some(label);
        }
        if let Some(value) = base.accessibility_value.borrow().clone() {
            semantics.value = Some(value);
        }
        if let Some(hint) = base.accessibility_hint.borrow().clone() {
            semantics.hint = Some(hint);
        }
        if let Some(identifier) = base.accessibility_identifier.borrow().clone() {
            semantics.identifier = Some(identifier);
        }
        semantics.child_behavior = base.accessibility_children.get();
        semantics.state.focused = self.focus_state() != FocusState::Unfocused;
        Some(semantics.clone())
    }
    #[doc(hidden)]
    fn intrinsic_accessibility_semantics(
        &self,
    ) -> Option<crate::accessibility::AccessibilitySemantics> {
        self.as_ui_element()
            .intrinsic_accessibility_semantics
            .borrow()
            .clone()
    }
    #[doc(hidden)]
    fn set_intrinsic_accessibility_semantics(
        &self,
        semantics: crate::accessibility::AccessibilitySemantics,
    ) {
        *self
            .as_ui_element()
            .intrinsic_accessibility_semantics
            .borrow_mut() = Some(semantics);
        self.request_accessibility_update();
    }
    #[doc(hidden)]
    fn set_intrinsic_accessibility_state(&self, state: crate::accessibility::AccessibilityState) {
        let mut semantics = self.intrinsic_accessibility_semantics().unwrap_or_else(|| {
            crate::accessibility::AccessibilitySemantics::new(
                crate::accessibility::AccessibilityRole::Group,
            )
        });
        semantics.state = state;
        self.set_intrinsic_accessibility_semantics(semantics);
    }
    fn set_accessibility_host(
        &self,
        host: Option<Rc<dyn crate::accessibility::AccessibilityHost>>,
    ) {
        *self.as_ui_element().accessibility_host.borrow_mut() = host;
    }
    fn request_accessibility_update(&self) {
        let mut current = self.as_ui_element().visual_collection.owner_rc();
        while let Some(node) = current {
            if let Some(host) = node.as_ui_element().accessibility_host.borrow().clone() {
                host.request_accessibility_update();
                return;
            }
            current = node
                .visual_parent()
                .and_then(|parent| parent.as_ui_element().visual_collection.owner_rc());
        }
    }
    fn set_accessibility_role(&self, role: crate::accessibility::AccessibilityRole) {
        self.as_ui_element().accessibility_role.set(Some(role));
        self.request_accessibility_update();
    }
    fn set_accessibility_label(&self, label: &str) {
        *self.as_ui_element().accessibility_label.borrow_mut() = Some(label.to_string());
        self.request_accessibility_update();
    }
    fn set_accessibility_value(&self, value: &str) {
        *self.as_ui_element().accessibility_value.borrow_mut() = Some(value.to_string());
        self.request_accessibility_update();
    }
    fn set_accessibility_hint(&self, hint: &str) {
        *self.as_ui_element().accessibility_hint.borrow_mut() = Some(hint.to_string());
        self.request_accessibility_update();
    }
    fn set_accessibility_identifier(&self, identifier: &str) {
        *self.as_ui_element().accessibility_identifier.borrow_mut() = Some(identifier.to_string());
        self.request_accessibility_update();
    }
    fn set_accessibility_hidden(&self, hidden: bool) {
        self.as_ui_element().accessibility_hidden.set(hidden);
        self.request_accessibility_update();
    }
    fn set_accessibility_children(
        &self,
        behavior: crate::accessibility::AccessibilityChildBehavior,
    ) {
        self.as_ui_element().accessibility_children.set(behavior);
        self.request_accessibility_update();
    }
    fn set_on_accessibility_action(
        &self,
        callback: Box<dyn Fn(crate::accessibility::AccessibilityAction)>,
    ) {
        *self
            .as_ui_element()
            .accessibility_action_handler
            .borrow_mut() = Some(callback);
        self.request_accessibility_update();
    }
    fn invoke_accessibility_action(
        &self,
        action: crate::accessibility::AccessibilityAction,
    ) -> bool {
        let base = self.as_ui_element();
        let callback = base.accessibility_action_handler.borrow_mut().take();
        let Some(callback) = callback else {
            return false;
        };
        callback(action);
        let mut slot = base.accessibility_action_handler.borrow_mut();
        if slot.is_none() {
            *slot = Some(callback);
        }
        true
    }
    /// WPF's `UIElement.InvalidateVisual`: invalidates arrange state and asks the host for an
    /// asynchronous layout/render pass. The pass records this Visual's RenderGroup again.
    ///
    /// Deliberately still an alias for `invalidate_arrange` rather than `invalidate_render` —
    /// `invalidate()` has many existing call sites across this crate and both backends that have
    /// never been individually audited for whether the change they guard could affect
    /// `measure_override`/`arrange_override` (font/text/size/margin/visibility changes must stay
    /// `Arrange` or `Measure`; only a provably paint-only change is safe to migrate to
    /// `invalidate_render`). See `InvalidationKind::Render`'s own doc comment.
    ///
    /// Layout result reuse (#288) follows WinUI: like WPF's `InvalidateVisual`, this invalidates
    /// arrange only, so a valid Measure result is reused. A change that can affect
    /// `measure_override`'s result must call `invalidate_measure` instead.
    #[track_caller]
    fn invalidate(&self) {
        self.invalidate_arrange();
    }
    /// Paint-only invalidation: this element's `RenderGroup` commands must be re-recorded, but
    /// nothing about its measured or arranged geometry is in question, so a host may skip
    /// `layout_root` entirely for this pass. See `InvalidationKind::Render`'s own doc comment on
    /// why callers must self-audit before using this instead of `invalidate()`.
    #[track_caller]
    fn invalidate_render(&self) {
        request_relayout(self.as_ui_element(), InvalidationKind::Render);
    }
    /// WinUI3's `UIElement.InvalidateArrange` — marks this element's `arranged_width`/
    /// `arranged_height`/`arranged_offset` `None` (to be recomputed by the next `arrange` pass) and
    /// asks for a redraw. `measured_size` stays valid — only where this element ends up, not how
    /// big it wants to be, is in question (e.g. `UIElement::set_horizontal_alignment`).
    #[track_caller]
    fn invalidate_arrange(&self) {
        crate::ui::layout_cache::mark_arrange_invalid(self.as_ui_element());
        self.as_ui_element().arranged_width.set(None);
        self.as_ui_element().arranged_height.set(None);
        self.as_ui_element().arranged_offset.set(None);
        request_relayout(self.as_ui_element(), InvalidationKind::Arrange);
    }
    /// WinUI3's `UIElement.InvalidateMeasure` — marks this element's `measured_size` *and*
    /// `arranged_width`/`arranged_height`/`arranged_offset` all `None` (a changed desired size
    /// can't leave a stale arrangement behind) and asks for a redraw. The strongest of the three —
    /// use whenever a change could affect `measure_override`'s result (e.g. `UIElement::set_margin`,
    /// `set_width`).
    #[track_caller]
    fn invalidate_measure(&self) {
        crate::ui::layout_cache::mark_measure_invalid(self.as_ui_element());
        self.as_ui_element().measured_size.set(None);
        self.as_ui_element().arranged_width.set(None);
        self.as_ui_element().arranged_height.set(None);
        self.as_ui_element().arranged_offset.set(None);
        request_relayout(self.as_ui_element(), InvalidationKind::Measure);
    }
    /// Registers a handler for a `#[routed]`-tagged field named `name` on this element — see this
    /// struct's own `routed_handlers` doc comment for the erasure convention.
    fn register_routed_handler<T: 'static>(
        &self,
        name: &'static str,
        handler: Box<dyn Fn(&T, &RoutedEventArgs)>,
    ) where
        Self: Sized,
    {
        register_routed_handler(&self.as_ui_element().routed_handlers, name, handler);
    }
    /// Registers a handler for `name` that also runs when an earlier handler (on this element or
    /// a descendant) already set `handled` — WinUI3's `AddHandler(..., handledEventsToo: true)`.
    fn register_routed_handler_handled_too<T: 'static>(
        &self,
        name: &'static str,
        handler: Box<dyn Fn(&T, &RoutedEventArgs)>,
    ) where
        Self: Sized,
    {
        register_routed_handler_handled_too(&self.as_ui_element().routed_handlers, name, handler);
    }
    /// Stores an attached-property value under `(owner, field)` — e.g. `("Grid", "row")` — type-
    /// erased into the shared `attached` bag (see that field's own doc comment). `owner`/`field` are
    /// always compile-time-known string literals from `elwindui-codegen`'s `emit_attached_setters`,
    /// which also picks `T` via an explicit turbofish matching the `#[attached]` field's declared
    /// type — never inferred from `value` alone, since a mismatched inferred type here would make
    /// `get_attached`'s `downcast_ref` silently miss and fall back to its caller's default.
    ///
    /// An attached property is a layout input of the Visual parent that owns it (`Grid` reads
    /// `Grid::row`/`Grid::column` in both overrides), so the parent's Measure is invalidated too,
    /// as WinUI `CFrameworkElement::OnPropertyChanged` invalidates the parent Grid's Measure when a
    /// child's `Grid.Row`/`Grid.Column` changes. The child's own DesiredSize may be unchanged, so
    /// its dirty path alone would let the parent reuse its old placement.
    fn set_attached<T: 'static>(&self, owner: &'static str, field: &'static str, value: T)
    where
        Self: Sized,
    {
        self.as_ui_element()
            .attached
            .borrow_mut()
            .insert((owner, field), Box::new(value));
        self.invalidate_measure();
        let parent = self
            .as_ui_element()
            .visual_parent
            .borrow()
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(parent) = parent {
            parent.invalidate_measure();
        }
    }
    /// Stores a concrete, equality-aware attached-property value only when its effective value
    /// changes. The generic `set_attached` surface intentionally remains type-erased and accepts
    /// values that do not implement `PartialEq`; producers with known equality semantics may use
    /// this narrow helper to suppress repeated layout invalidation.
    fn set_attached_if_changed<T: PartialEq + 'static>(
        &self,
        owner: &'static str,
        field: &'static str,
        value: T,
    ) -> bool
    where
        Self: Sized,
    {
        let unchanged = self
            .as_ui_element()
            .attached
            .borrow()
            .get(&(owner, field))
            .and_then(|current| current.downcast_ref::<T>())
            .is_some_and(|current| current == &value);
        if unchanged {
            if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
                eprintln!(
                    "[perf] attached_writer method=set_attached_if_changed owner={owner} field={field} effective_changed=false actual_invalidate=false"
                );
            }
            return false;
        }
        self.set_attached(owner, field, value);
        if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
            eprintln!(
                "[perf] attached_writer method=set_attached_if_changed owner={owner} field={field} effective_changed=true actual_invalidate=true"
            );
        }
        true
    }
    /// Reads an attached-property value previously stored under `(owner, field)`, or `default` if
    /// absent (never set on this element, or set with a different `T` — the same `downcast_ref`
    /// miss as an absent key). Callers are the *owner* component's own layout code (e.g. `Grid`'s
    /// `grid_cell_of`), which knows its own attached field's concrete type — see `set_attached`'s
    /// own doc comment for why the type must agree between writer and reader.
    fn get_attached<T: Clone + 'static>(
        &self,
        owner: &'static str,
        field: &'static str,
        default: T,
    ) -> T
    where
        Self: Sized,
    {
        self.as_ui_element()
            .attached
            .borrow()
            .get(&(owner, field))
            .and_then(|v| v.downcast_ref::<T>())
            .cloned()
            .unwrap_or(default)
    }
    /// Called by whatever backend host (`TreeHost::set_tree`/`TreeHost::set_tree`) is
    /// about to own this element as the root of a hosted tree — see `invalidate_host`'s own doc
    /// comment. `None` un-registers (e.g. a host discarding a tree it no longer owns).
    fn set_invalidate_host(&self, host: Option<Rc<dyn RelayoutHost>>) {
        *self.as_ui_element().invalidate_host.borrow_mut() = host;
    }
    /// Called by a backend host when this element becomes or ceases to be the root of its hosted
    /// tree. Descendants discover this registration by walking their Visual-parent chain.
    fn set_coordinate_host(&self, host: Option<Rc<dyn CoordinateHost>>) {
        *self.as_ui_element().coordinate_host.borrow_mut() = host;
    }
    /// Registers the host capability used to cancel an implicit gesture before subtree teardown.
    /// Backend hosts set this only on the root they own and clear it when ownership ends.
    fn set_pointer_gesture_host(&self, host: Option<Rc<dyn PointerGestureHost>>) {
        *self.as_ui_element().pointer_gesture_host.borrow_mut() = host;
    }
    /// Registers the frame/runtime capability on a hosted root.
    fn set_animation_frame_host(&self, host: Option<Rc<dyn AnimationFrameHost>>) {
        let previous = std::mem::replace(
            &mut *self.as_ui_element().animation_frame_host.borrow_mut(),
            host,
        );
        if let Some(previous) = previous {
            previous.animation_runtime().discard_layout_reflows();
        }
    }
    /// Flushes the owning host's pending interactive arrange, if the backend supports it.
    fn flush_interactive_relayout(&self) {
        flush_interactive_relayout(self.as_ui_element());
    }
    /// Converts a point from this element's hosted-tree root coordinate space to normalized
    /// logical desktop coordinates.
    fn root_to_screen(&self, point: Point) -> Option<Point> {
        coordinate_host(self.as_ui_element()).and_then(|host| host.root_to_screen(point))
    }
    /// Converts normalized logical desktop coordinates to this element's hosted-tree root space.
    fn screen_to_root(&self, point: Point) -> Option<Point> {
        coordinate_host(self.as_ui_element()).and_then(|host| host.screen_to_root(point))
    }
    /// WinUI3's `Control.IsTabStop` — see `UIElement::tab_stop`'s own doc comment.
    fn is_tab_stop(&self) -> bool {
        self.as_ui_element().tab_stop.get()
    }
    fn set_tab_stop(&self, value: bool) {
        self.as_ui_element().tab_stop.set(value);
    }
    /// WinUI3's `Control.TabIndex` — see `UIElement::focus_order`'s own doc comment.
    fn focus_order(&self) -> Option<i32> {
        self.as_ui_element().focus_order.get()
    }
    fn set_focus_order(&self, value: Option<i32>) {
        self.as_ui_element().focus_order.set(value);
    }
    /// WinUI3's `Control.FocusState` — see `UIElement::focus_state`'s own doc comment. Written only
    /// by `crate::focus::FocusTracker::set_focus`/`clear_focus`, never directly.
    fn focus_state(&self) -> FocusState {
        self.as_ui_element().focus_state.get()
    }
    /// `pub(crate)`-in-spirit (public for `crate::focus::FocusTracker`'s sake, which lives in a
    /// sibling module of this same crate — there is no narrower visibility that still reaches it):
    /// not meant to be called from outside `FocusTracker`. See `UIElement::focus_state`'s own doc
    /// comment.
    fn set_focus_state(&self, value: FocusState) {
        self.as_ui_element().focus_state.set(value);
        self.request_accessibility_update();
    }
    /// Called by whatever backend host is about to own this element as the root of a hosted tree —
    /// the `FocusHost` counterpart to `set_invalidate_host`, set at the same time by the same
    /// caller. `None` un-registers.
    fn set_focus_host(&self, host: Option<Rc<dyn FocusHost>>) {
        *self.as_ui_element().focus_host.borrow_mut() = host;
    }
    /// Registers a `#[shortcut(...)]`-annotated field's binding on this element — see
    /// `UIElement::declared_shortcuts`'s own doc comment.
    fn declare_shortcut(&self, decl: crate::input::ShortcutDecl) {
        self.as_ui_element()
            .declared_shortcuts
            .borrow_mut()
            .push(decl);
    }
    /// Registers a pre-unmount hook invoked before descending into this element's visual children.
    /// Returning `false` aborts descending into this element's subtree (e.g. already unmounting or unmounted).
    fn add_begin_unmount_hook(&self, hook: Box<dyn Fn() -> bool>) {
        self.as_ui_element()
            .begin_unmount_hooks
            .borrow_mut()
            .push(hook);
    }
    /// Registers a deferred mount callback.  The callback is invoked once, when this element is
    /// first inserted into a Visual parent.  This is an internal lifecycle surface used by
    /// generated ControlTemplate factories; ordinary components continue to run their own
    /// `on_mount` inline from their generated mount path.
    #[doc(hidden)]
    fn add_mount_hook(&self, hook: Box<dyn Fn()>) {
        self.as_ui_element().mount_hooks.borrow_mut().push(hook);
    }
    /// Runs and clears deferred mount callbacks after a Visual-parent edge has been installed.
    /// Taking the vector before invoking callbacks keeps reentrant tree mutation safe and makes
    /// each registered callback exactly-once.
    #[doc(hidden)]
    fn run_mount_hooks(&self) {
        let hooks = std::mem::take(&mut *self.as_ui_element().mount_hooks.borrow_mut());
        for hook in hooks {
            hook();
        }
    }
    /// Invokes all registered begin-unmount hooks. Returns `true` if unmount traversal should continue.
    fn begin_unmount(&self) -> bool {
        let hooks = self.as_ui_element().begin_unmount_hooks.borrow();
        let mut proceed = true;
        for hook in hooks.iter() {
            if !hook() {
                proceed = false;
            }
        }
        proceed
    }
    /// Registers an unmount teardown callback on this element (invoked when this element or its
    /// subtree is unmounted).
    fn add_unmount_hook(&self, hook: Box<dyn Fn()>) {
        self.as_ui_element().unmount_hooks.borrow_mut().push(hook);
    }
    /// Teardown this element: invokes all registered unmount hooks and clears host / environment references.
    fn unmount(&self) {
        let hooks = std::mem::take(&mut *self.as_ui_element().unmount_hooks.borrow_mut());
        self.as_ui_element()
            .begin_unmount_hooks
            .borrow_mut()
            .clear();
        self.as_ui_element().mount_hooks.borrow_mut().clear();
        for hook in hooks {
            hook();
        }
        *self.as_ui_element().invalidate_host.borrow_mut() = None;
        *self.as_ui_element().coordinate_host.borrow_mut() = None;
        *self.as_ui_element().pointer_gesture_host.borrow_mut() = None;
        let animation_frame_host = self
            .as_ui_element()
            .animation_frame_host
            .borrow_mut()
            .take();
        if let Some(host) = animation_frame_host {
            host.animation_runtime().discard_layout_reflows();
        }
        *self.as_ui_element().focus_host.borrow_mut() = None;
        *self.as_ui_element().accessibility_host.borrow_mut() = None;
        *self
            .as_ui_element()
            .accessibility_action_handler
            .borrow_mut() = None;
        *self.as_ui_element().environment.borrow_mut() = None;
    }
    /// Every `#[shortcut(...)]` this element has declared — see `UIElement::declared_shortcuts`'s
    /// own doc comment. A host's own `set_tree` calls this on every node while walking a freshly-set
    /// tree, feeding each result into its `ShortcutRegistry`.
    fn declared_shortcuts(&self) -> Vec<crate::input::ShortcutDecl> {
        self.as_ui_element().declared_shortcuts.borrow().clone()
    }
    /// WinUI3's `Control.Focus()` — forces this element to become its hosted tree's focused
    /// element, always with `FocusState::Programmatic` (see `FocusHost::request_focus`'s own doc
    /// comment). Walks up the Visual-parent chain (mirroring `request_relayout`) looking for the
    /// `FocusHost` a backend host registered via `set_focus_host`. Returns `false` if this element
    /// isn't a tab stop, isn't part of a hosted tree, or the containing tree has no host wired up
    /// (e.g. a standalone test tree).
    fn focus(&self) -> bool {
        let target = self.as_ui_element().visual_collection.owner_rc();
        match target {
            Some(target) => request_focus(&target),
            None => false,
        }
    }
    /// Clears the hosted focus only when this element owns the currently-focused subtree.
    fn clear_focus_in_subtree(&self) -> bool {
        let subtree = self.as_ui_element().visual_collection.owner_rc();
        subtree.is_some_and(|subtree| clear_focus_in_subtree(&subtree))
    }
    /// WinUI3's `UIElement.Measure(Size availableSize)` — computes this element's own desired size
    /// (margin-inclusive) against `available`, recursing into children as `measure_override` (still
    /// freely overridable, unlike this method) needs them, and caches the result in
    /// `measured_size()`. `void` like WinUI3's own `Measure` — callers read the result back via
    /// `measured_size()` rather than this method's return value (there isn't one).
    ///
    /// Like WinUI3, a call on an element whose Measure is still valid, with a bit-identical
    /// `available`, returns without running `measure_override` or visiting children. A valid
    /// element on a measure dirty path re-measures only its dirty children and runs its own
    /// override only if one of their desired sizes changed. See `crate::ui::layout_cache`.
    fn measure(&self, available: Size) {
        let base = self.as_ui_element();
        let cache = &base.layout_cache;
        match cache.measure_reuse(available, base.measured_size.get()) {
            crate::ui::layout_cache::MeasureReuse::Clean => return,
            crate::ui::layout_cache::MeasureReuse::DirtyPath => {
                if crate::ui::layout_cache::remeasure_dirty_path(base) {
                    return;
                }
            }
            crate::ui::layout_cache::MeasureReuse::Full => {}
        }
        let previous_desired = cache.last_desired();
        cache.begin_full_measure();
        // WinUI `GetIsMeasuringSelf`: template application and the override may invalidate this
        // element while it measures itself; the result produced here is already current.
        cache.set_measuring_self(true);
        let result = if !self.participates_in_layout() {
            Size {
                width: 0.0,
                height: 0.0,
            }
        } else {
            let _ = self.apply_template();
            let inner_available = constrain(
                self,
                shrink_by_margin(available, self.presentation_margin()),
            );
            crate::ui::layout_cache::count_measure_override();
            let desired = constrain(self, self.measure_override(inner_available));
            grow_by_margin(desired, self.presentation_margin())
        };
        cache.set_measuring_self(false);
        self.as_ui_element().measured_size.set(Some(result));
        cache.finish_measure(available, result);
        crate::ui::layout_cache::notify_parent_of_desired_change(base, previous_desired);
    }
    /// WinUI3's `UIElement.Arrange(Rect finalRect)` — `finalRect` is relative to this element's own
    /// parent (not absolute screen/window coordinates — see `elwindui_core::ui::layout_root`'s
    /// `collect_render_items` for where absolute positions actually get computed, by walking down
    /// accumulating each element's own `arranged_offset`). Applies this element's own margin and
    /// alignment against `finalRect` to compute its final position+size, caches those into
    /// `arranged_width`/`arranged_height`/`arranged_offset` (this element sets its *own*
    /// `arranged_offset` here — it is not set by the parent), then delegates arranging any children
    /// entirely to `arrange_override` (still freely overridable), which calls `child.arrange(..)`
    /// itself for each one it has.
    fn arrange(&self, final_rect: Rect) {
        if !self.participates_in_layout() {
            // An exiting Visual is no longer laid out, but its last arranged geometry is the
            // baseline needed by render backends to keep its transition visible. Ordinary
            // non-participating elements (for example `Visibility::Collapsed`) still clear their
            // arranged geometry so they cannot accidentally occupy a stale render slot.
            if self.visual_participation() == VisualParticipation::Exiting {
                return;
            }
            self.as_ui_element().layout_cache.forget_arrangement();
            self.as_ui_element().arranged_width.set(Some(0.0));
            self.as_ui_element().arranged_height.set(Some(0.0));
            // `arranged_offset` is set too (unlike width/height, which the non-participating
            // case above always resets, this used to leave a stale offset from the last time
            // this element *did* arrange) — a reader that only checks `arranged_offset().is_some()`
            // to decide "has this element ever been positioned" would otherwise see a leftover
            // real position for an element that currently contributes nothing to the tree.
            self.as_ui_element()
                .arranged_offset
                .set(Some(Point { x: 0.0, y: 0.0 }));
            return;
        }
        // WinUI3 `ArrangeInternal`: a pending Measure runs first, with the element's previous
        // constraint (the final size only if it was never measured). A pending Measure also
        // covers a measure dirty path below this element, which WinUI's layout manager always
        // resolves before arranging.
        if let Some(constraint) = crate::ui::layout_cache::pending_measure_constraint(
            self.as_ui_element(),
            Size {
                width: final_rect.width,
                height: final_rect.height,
            },
        ) {
            let previous = self.as_ui_element().layout_cache.last_desired();
            let cache = &self.as_ui_element().layout_cache;
            cache.set_measuring_during_arrange(true);
            self.measure(constraint);
            cache.set_measuring_during_arrange(false);
            crate::ui::layout_cache::note_measure_during_arrange(self.as_ui_element(), previous);
        }
        let cache = &self.as_ui_element().layout_cache;
        match cache.arrange_reusable(final_rect, self.arranged_offset().is_some()) {
            Some(false) => return,
            Some(true) => {
                if crate::ui::layout_cache::rearrange_dirty_path(self.as_ui_element()) {
                    return;
                }
            }
            None => {}
        }
        cache.begin_full_arrange(final_rect);
        let desired_with_margin = self.measured_size().unwrap_or_default();
        let slot = shrink_rect_by_margin(final_rect, self.presentation_margin());
        let desired_without_margin =
            shrink_by_margin(desired_with_margin, self.presentation_margin());
        // Explicit dimensions constrain the element's desired size, not the space its parent
        // granted it. Keep the original slot intact so Center/Right/Bottom alignment can position
        // that explicit size within it. Stretch with an explicit dimension retains the existing
        // leading-edge placement, since the explicit dimension prevents filling the slot.
        let horizontal_alignment = if self.presentation_width().is_some()
            && self.horizontal_alignment() == HorizontalAlignment::Stretch
        {
            HorizontalAlignment::Left
        } else {
            self.horizontal_alignment()
        };
        let vertical_alignment = if self.presentation_height().is_some()
            && self.vertical_alignment() == VerticalAlignment::Stretch
        {
            VerticalAlignment::Top
        } else {
            self.vertical_alignment()
        };
        let own_rect = align_within(
            slot,
            desired_without_margin,
            horizontal_alignment,
            vertical_alignment,
        );
        let own_size = Size {
            width: own_rect.width,
            height: own_rect.height,
        };
        self.as_ui_element()
            .arranged_width
            .set(Some(own_size.width));
        self.as_ui_element()
            .arranged_height
            .set(Some(own_size.height));
        self.as_ui_element().arranged_offset.set(Some(Point {
            x: own_rect.x,
            y: own_rect.y,
        }));
        crate::ui::layout_cache::count_arrange_override();
        self.arrange_override(own_size);
    }
    /// The parent property-inheritance (font, and any future inherited property) should walk from
    /// this element — which tree to follow is the *caller's* choice (指示書 §14), not a fixed
    /// per-element policy: font resolution always passes `Visual` (指示書 §13), while some future
    /// consumer wanting `DataContext`-style inheritance would pass `Logical`. `Logical` falls back to
    /// `Visual` when there's no logical parent, matching WinUI3's own
    /// `GetInheritanceParentInternal()` fallback behavior (指示書 §14).
    ///
    /// Overridable so a Popup/Portal/ControlTemplate-style element whose *visual* parent doesn't
    /// reach its real inheritance source (指示書 §28) can substitute its own answer — no such
    /// override exists yet (未対応, see `docs/design/runtime/text_design.md`), but the hook is here.
    #[overridable]
    fn inheritance_parent(&self, kind: InheritanceParentKind) -> Option<Rc<dyn UIElementExt>> {
        match kind {
            InheritanceParentKind::Visual => self.visual_parent(),
            InheritanceParentKind::Logical => self.parent().or_else(|| self.visual_parent()),
        }
    }
    /// Downcast hook for the font-inheritance walk (`inherited_text_style`) — the `TextStyleOwner`
    /// analogue of `try_as_native_control` just above, same shape and same rationale: `None` for
    /// every `UIElement` that doesn't hold a `TextStyleStorage` of its own (`Grid`/`Layout`/`Shape`/
    /// `Image`/... — 指示書 §11 requires these stay transparent to inheritance, not blocking it),
    /// `Some(self)` for `Control`/`TextBlock`/each backend's own `NativeControl`.
    #[overridable]
    fn as_text_style_owner(&self) -> Option<&dyn TextStyleOwner> {
        None
    }
}

thread_local! {
    static UPDATING_DURING_LAYOUT: Cell<bool> = const { Cell::new(false) };
}

/// Runs `update`, which changes elements while an ancestor of theirs is in its Measure, without
/// asking the host for another layout pass. The changed elements are still invalidated.
///
/// The caller must measure every element `update` changes before its own Measure returns, and each
/// one whose drawing changes must also change its arranged size, which re-records it. An ancestor
/// that the same pass arranges afterwards may also have its Arrange alone invalidated, and so may
/// a child that its parent's Arrange arranges right after `update`. An element may invalidate its
/// parent's Measure from its own: the parent's walk of dirty children then runs it in this pass.
#[doc(hidden)]
pub fn update_during_layout(update: impl FnOnce()) {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            UPDATING_DURING_LAYOUT.with(|updating| updating.set(self.0));
        }
    }
    let _restore = Restore(UPDATING_DURING_LAYOUT.with(|updating| updating.replace(true)));
    update();
}

/// Shared implementation for `UIElement::invalidate`/`invalidate_arrange`/`invalidate_measure` —
/// walks from `base`'s own element up to the root of whatever tree it's currently part of
/// (`UIElement::parent`, repeated until `None`) and, if that root has a `RelayoutHost` registered
/// (see `UIElement::invalidate_host`), asks it for a fresh layout pass. Takes `&UIElement`
/// (not `&dyn UIElement`) so the caller — a default trait method, where `Self` isn't known to be
/// `Sized`. A no-op if the Visual root has no registered host (e.g. a standalone test tree).
#[track_caller]
pub(crate) fn request_relayout(base: &UIElement, kind: InvalidationKind) {
    if UPDATING_DURING_LAYOUT.with(Cell::get) {
        return;
    }
    if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
        eprintln!("{}", format_invalidation_trace(kind, base.render_group_id));
    }
    let mut current: Option<Rc<dyn UIElementExt>> = base
        .visual_parent
        .borrow()
        .as_ref()
        .and_then(|w| w.upgrade());
    let mut host: Option<Rc<dyn RelayoutHost>> = base.invalidate_host.borrow().clone();
    while let Some(element) = current {
        host = element
            .as_ui_element()
            .invalidate_host
            .borrow()
            .clone()
            .or(host);
        current = element.visual_parent();
    }
    if let Some(host) = host {
        host.request_relayout(base.render_group_id, kind);
    }
}

/// Formats the authoritative invalidation request record only when perf tracing is enabled by
/// the caller. The `#[track_caller]` boundary is intentionally here rather than in the host
/// scheduler: the location is the Core producer that requested invalidation, while the host only
/// knows that it received a request. Paths are reduced to repository-relative names so a live log
/// never exposes an absolute checkout path.
#[track_caller]
fn format_invalidation_trace(kind: InvalidationKind, render_group_id: u64) -> String {
    let location = std::panic::Location::caller();
    let file = location.file().replace('\\', "/");
    let caller = ["crates/", "tests/", "examples/"]
        .iter()
        .find_map(|prefix| file.find(prefix).map(|index| file[index..].to_owned()))
        .unwrap_or_else(|| "<external>".to_owned());
    format!(
        "[perf] invalidation_request kind={kind:?} group={render_group_id} caller={caller}:{}:{}",
        location.line(),
        location.column()
    )
}

fn schedule_scalar_animation(
    base: &UIElement,
    channel: AnimationChannel,
    target: f32,
    animation: Animation,
    kind: InvalidationKind,
    apply: fn(&UIElement, f32),
) -> bool {
    let Some(owner) = base.visual_collection.owner_rc() else {
        return false;
    };
    if owner
        .effective_environment()
        .get::<crate::environment::ReduceMotionEnvironment>()
    {
        return false;
    }
    let Some(host) = animation_frame_host(base) else {
        return false;
    };
    let runtime = host.animation_runtime();
    let weak: Weak<dyn UIElementExt> = Rc::downgrade(&owner);
    runtime.animate(
        owner.render_group_id(),
        channel,
        AnimatedValue::Scalar(match channel {
            AnimationChannel::Opacity => base.presentation_opacity.get(),
            AnimationChannel::Margin => base.presentation_margin.get(),
            AnimationChannel::Width => base.presentation_width.get().unwrap_or(target),
            AnimationChannel::Height => base.presentation_height.get().unwrap_or(target),
            AnimationChannel::MinWidth => base.presentation_min_width.get().unwrap_or(target),
            AnimationChannel::MinHeight => base.presentation_min_height.get().unwrap_or(target),
            AnimationChannel::MaxWidth => base.presentation_max_width.get().unwrap_or(target),
            AnimationChannel::MaxHeight => base.presentation_max_height.get().unwrap_or(target),
            AnimationChannel::VisualTransform | AnimationChannel::TransitionVisualTransform => {
                unreachable!("scalar channel required")
            }
            AnimationChannel::TransitionOpacity => base.transition_opacity.get(),
        }),
        AnimatedValue::Scalar(target),
        animation,
        Box::new(move |value: AnimatedValue| {
            let AnimatedValue::Scalar(value) = value else {
                return;
            };
            let owner: Option<Rc<dyn UIElementExt>> = weak.upgrade();
            if let Some(owner) = owner {
                let base = owner.as_ui_element();
                apply(base, value);
                crate::ui::layout_cache::mark_invalid_for_kind(base, kind);
                request_relayout(base, kind);
            }
        }),
    );
    if runtime.take_frame_request() {
        host.request_animation_frame();
    }
    true
}

fn schedule_transform_animation(
    base: &UIElement,
    target: VisualTransform,
    animation: Animation,
) -> bool {
    let Some(owner) = base.visual_collection.owner_rc() else {
        return false;
    };
    if owner
        .effective_environment()
        .get::<crate::environment::ReduceMotionEnvironment>()
    {
        return false;
    }
    let Some(host) = animation_frame_host(base) else {
        return false;
    };
    let runtime = host.animation_runtime();
    let weak: Weak<dyn UIElementExt> = Rc::downgrade(&owner);
    runtime.animate(
        owner.render_group_id(),
        AnimationChannel::VisualTransform,
        AnimatedValue::Transform(base.presentation_visual_transform.get()),
        AnimatedValue::Transform(target),
        animation,
        Box::new(move |value: AnimatedValue| {
            let AnimatedValue::Transform(value) = value else {
                return;
            };
            let owner: Option<Rc<dyn UIElementExt>> = weak.upgrade();
            if let Some(owner) = owner {
                let base = owner.as_ui_element();
                base.presentation_visual_transform.set(value);
                request_relayout(base, InvalidationKind::Render);
            }
        }),
    );
    if runtime.take_frame_request() {
        host.request_animation_frame();
    }
    true
}

fn transition_channel_count(opacity: f32, transform: VisualTransform) -> usize {
    usize::from((opacity - 1.0).abs() > f32::EPSILON)
        + usize::from(transform != VisualTransform::IDENTITY)
}

/// Starts an insertion transition after the node has been inserted into its retained Visual
/// parent. The logical target remains unchanged; only presentation state is driven by the runtime.
pub fn start_enter_transition(
    node: &Rc<dyn UIElementExt>,
    transition: &Transition,
    animation: Animation,
) -> bool {
    let base = node.as_ui_element();
    let (start_opacity, start_transform) = transition.effect(true);
    let channels = transition_channel_count(start_opacity, start_transform);
    if channels == 0 || animation.is_immediate() {
        base.transition_opacity.set(1.0);
        base.transition_visual_transform
            .set(VisualTransform::IDENTITY);
        node.invalidate_render();
        return true;
    }
    if base
        .effective_environment()
        .get::<crate::environment::ReduceMotionEnvironment>()
    {
        base.transition_opacity.set(1.0);
        base.transition_visual_transform
            .set(VisualTransform::IDENTITY);
        node.invalidate_render();
        return true;
    }
    let Some(host) = animation_frame_host(base) else {
        base.transition_opacity.set(1.0);
        base.transition_visual_transform
            .set(VisualTransform::IDENTITY);
        node.invalidate_render();
        return true;
    };
    base.transition_opacity.set(start_opacity);
    base.transition_visual_transform.set(start_transform);
    node.invalidate_render();
    let pending = Rc::new(Cell::new(channels));
    let weak: Weak<dyn UIElementExt> = Rc::downgrade(node);
    let runtime = host.animation_runtime();
    if (start_opacity - 1.0).abs() > f32::EPSILON {
        let pending = Rc::clone(&pending);
        let weak = weak.clone();
        runtime.animate_with_completion(
            node.render_group_id(),
            AnimationChannel::TransitionOpacity,
            AnimatedValue::Scalar(start_opacity),
            AnimatedValue::Scalar(1.0),
            animation,
            Box::new(move |value: AnimatedValue, finished: bool| {
                let node: Option<Rc<dyn UIElementExt>> = weak.upgrade();
                if let Some(node) = node {
                    let base: &UIElement = node.as_ui_element();
                    base.transition_opacity.set(match value {
                        AnimatedValue::Scalar(value) => value,
                        _ => return,
                    });
                    node.invalidate_render();
                }
                if finished {
                    pending.set(pending.get().saturating_sub(1));
                }
            }),
        );
    }
    if start_transform != VisualTransform::IDENTITY {
        let pending = Rc::clone(&pending);
        let weak = weak.clone();
        runtime.animate_with_completion(
            node.render_group_id(),
            AnimationChannel::TransitionVisualTransform,
            AnimatedValue::Transform(start_transform),
            AnimatedValue::Transform(VisualTransform::IDENTITY),
            animation,
            Box::new(move |value: AnimatedValue, finished: bool| {
                let node: Option<Rc<dyn UIElementExt>> = weak.upgrade();
                if let Some(node) = node {
                    let base: &UIElement = node.as_ui_element();
                    base.transition_visual_transform.set(match value {
                        AnimatedValue::Transform(value) => value,
                        _ => return,
                    });
                    node.invalidate_render();
                }
                if finished {
                    pending.set(pending.get().saturating_sub(1));
                }
            }),
        );
    }
    if runtime.take_frame_request() {
        host.request_animation_frame();
    }
    true
}

/// Begins an exit transition and retains the node in the Visual tree until all presentation
/// channels finish. The caller must have already removed the node from its logical collection.
pub fn start_exit_transition(
    node: &Rc<dyn UIElementExt>,
    transition: &Transition,
    animation: Animation,
) -> bool {
    if !begin_exit(node) {
        return false;
    }
    let base = node.as_ui_element();
    let (target_opacity, target_transform) = transition.effect(false);
    let channels = transition_channel_count(target_opacity, target_transform);
    if channels == 0 || animation.is_immediate() {
        base.transition_opacity.set(target_opacity);
        base.transition_visual_transform.set(target_transform);
        finish_exit(node);
        return true;
    }
    if base
        .effective_environment()
        .get::<crate::environment::ReduceMotionEnvironment>()
    {
        base.transition_opacity.set(target_opacity);
        base.transition_visual_transform.set(target_transform);
        finish_exit(node);
        return true;
    }
    let Some(host) = animation_frame_host(base) else {
        base.transition_opacity.set(target_opacity);
        base.transition_visual_transform.set(target_transform);
        finish_exit(node);
        return true;
    };
    let pending = Rc::new(Cell::new(channels));
    let weak: Weak<dyn UIElementExt> = Rc::downgrade(node);
    let runtime = host.animation_runtime();
    if (target_opacity - 1.0).abs() > f32::EPSILON {
        let pending = Rc::clone(&pending);
        let weak = weak.clone();
        runtime.animate_with_completion(
            node.render_group_id(),
            AnimationChannel::TransitionOpacity,
            AnimatedValue::Scalar(base.transition_opacity.get()),
            AnimatedValue::Scalar(target_opacity),
            animation,
            Box::new(move |value: AnimatedValue, finished: bool| {
                let node: Option<Rc<dyn UIElementExt>> = weak.upgrade();
                if let Some(node) = node {
                    let base: &UIElement = node.as_ui_element();
                    base.transition_opacity.set(match value {
                        AnimatedValue::Scalar(value) => value,
                        _ => return,
                    });
                    node.invalidate_render();
                    if finished && pending.get() == 1 {
                        finish_exit(&node);
                    }
                }
                if finished {
                    pending.set(pending.get().saturating_sub(1));
                }
            }),
        );
    }
    if target_transform != VisualTransform::IDENTITY {
        let pending = Rc::clone(&pending);
        let weak = weak.clone();
        runtime.animate_with_completion(
            node.render_group_id(),
            AnimationChannel::TransitionVisualTransform,
            AnimatedValue::Transform(base.transition_visual_transform.get()),
            AnimatedValue::Transform(target_transform),
            animation,
            Box::new(move |value: AnimatedValue, finished: bool| {
                let node: Option<Rc<dyn UIElementExt>> = weak.upgrade();
                if let Some(node) = node {
                    let base: &UIElement = node.as_ui_element();
                    base.transition_visual_transform.set(match value {
                        AnimatedValue::Transform(value) => value,
                        _ => return,
                    });
                    node.invalidate_render();
                    if finished && pending.get() == 1 {
                        finish_exit(&node);
                    }
                }
                if finished {
                    pending.set(pending.get().saturating_sub(1));
                }
            }),
        );
    }
    if runtime.take_frame_request() {
        host.request_animation_frame();
    }
    true
}

fn apply_opacity(base: &UIElement, value: f32) {
    base.presentation_opacity.set(value);
}

fn apply_margin(base: &UIElement, value: f32) {
    base.presentation_margin.set(value);
}

fn apply_width(base: &UIElement, value: f32) {
    base.presentation_width.set(Some(value));
}

fn apply_height(base: &UIElement, value: f32) {
    base.presentation_height.set(Some(value));
}

fn apply_min_width(base: &UIElement, value: f32) {
    base.presentation_min_width.set(Some(value));
}

fn apply_min_height(base: &UIElement, value: f32) {
    base.presentation_min_height.set(Some(value));
}

fn apply_max_width(base: &UIElement, value: f32) {
    base.presentation_max_width.set(Some(value));
}

fn apply_max_height(base: &UIElement, value: f32) {
    base.presentation_max_height.set(Some(value));
}

pub(crate) fn flush_interactive_relayout(base: &UIElement) {
    // Explicitly typed (issue #239): rust-analyzer, unlike rustc, cannot infer `current`'s type
    // from this chain alone before the `element.visual_parent()` call inside the loop below.
    let mut current: Option<Rc<dyn UIElementExt>> = base
        .visual_parent
        .borrow()
        .as_ref()
        .and_then(|w| w.upgrade());
    let mut host = base.invalidate_host.borrow().clone();
    while let Some(element) = current {
        host = element
            .as_ui_element()
            .invalidate_host
            .borrow()
            .clone()
            .or(host);
        current = element.visual_parent();
    }
    if let Some(host) = host {
        host.flush_interactive_relayout();
    }
}

/// Records that `owner` hosts the tree rooted at `root` in a nested backend host, so focus can move
/// between that tree and the one `owner` is in (`docs/design/runtime/input_focus_design.md`). A
/// previous owner of `root` is replaced. Both directions are weak, and neither the logical parent
/// nor environment inheritance is affected.
pub fn link_hosted_content(root: &Rc<dyn UIElementExt>, owner: &Rc<dyn UIElementExt>) {
    let previous = root
        .as_ui_element()
        .hosting_owner
        .replace(Some(Rc::downgrade(owner)))
        .and_then(|previous| previous.upgrade());
    if let Some(previous) = previous {
        remove_hosted_content(&previous, root);
    }
    remove_hosted_content(owner, root);
    owner
        .as_ui_element()
        .hosted_content
        .borrow_mut()
        .push(Rc::downgrade(root));
}

/// Undoes [`link_hosted_content`] for `root` if `owner` still is its owner; a `root` another owner
/// has adopted meanwhile is left alone.
pub fn unlink_hosted_content(root: &Rc<dyn UIElementExt>, owner: &Rc<dyn UIElementExt>) {
    remove_hosted_content(owner, root);
    if hosting_owner(root).is_some_and(|current| Rc::ptr_eq(&current, owner)) {
        *root.as_ui_element().hosting_owner.borrow_mut() = None;
    }
}

fn remove_hosted_content(owner: &Rc<dyn UIElementExt>, root: &Rc<dyn UIElementExt>) {
    owner
        .as_ui_element()
        .hosted_content
        .borrow_mut()
        .retain(|hosted| {
            hosted
                .upgrade()
                .is_some_and(|hosted| !Rc::ptr_eq(&hosted, root))
        });
}

/// The control hosting the nested tree rooted at `root`, if any.
pub(crate) fn hosting_owner(root: &Rc<dyn UIElementExt>) -> Option<Rc<dyn UIElementExt>> {
    root.as_ui_element()
        .hosting_owner
        .borrow()
        .as_ref()
        .and_then(Weak::upgrade)
}

/// The roots of the nested trees `owner` hosts, active or not.
pub(crate) fn hosted_content(owner: &Rc<dyn UIElementExt>) -> Vec<Rc<dyn UIElementExt>> {
    owner
        .as_ui_element()
        .hosted_content
        .borrow()
        .iter()
        .filter_map(Weak::upgrade)
        .collect()
}

/// Shared implementation for `UIElementExt::focus` — mirrors `request_relayout`'s "walk
/// `visual_parent` to the root, looking for the nearest registered host" shape, but (unlike
/// `request_relayout`, which only ever needs `base.render_group_id`, a plain `u64`) keeps `target`
/// itself as the fixed argument passed to whichever `FocusHost` is found, since `FocusHost::
/// request_focus` needs the real `Rc<dyn UIElementExt>` to hand to `FocusTracker::set_focus`.
pub(crate) fn request_focus(target: &Rc<dyn UIElementExt>) -> bool {
    // A target that cannot take focus (not a tab stop, or collapsed itself or under a collapsed
    // ancestor) is refused before any host runs, so no backend moves native focus for a request
    // Core would reject (#350).
    if !crate::focus::FocusTracker::can_focus(target) {
        return false;
    }
    let mut current = Some(Rc::clone(target));
    let mut host = target.as_ui_element().focus_host.borrow().clone();
    while let Some(element) = current {
        host = element.as_ui_element().focus_host.borrow().clone().or(host);
        current = element.visual_parent();
    }
    match host {
        Some(host) => host.request_focus(target),
        None => false,
    }
}

/// Clears the focus held in the nested hosts that elements of `subtree` own, at any depth.
fn clear_focus_in_hosted_content(subtree: &Rc<dyn UIElementExt>) -> bool {
    // Collected first: clearing runs focus handlers, which may change the tree.
    let mut nested = Vec::new();
    let mut pending = vec![Rc::clone(subtree)];
    while let Some(element) = pending.pop() {
        nested.extend(hosted_content(&element));
        pending.extend(element.visual_children());
    }
    let mut cleared = false;
    for root in &nested {
        cleared |= clear_focus_in_subtree(root);
    }
    cleared
}

/// Clears the focus held in `subtree`, including in the nested hosts its elements own.
pub(crate) fn clear_focus_in_subtree(subtree: &Rc<dyn UIElementExt>) -> bool {
    let cleared = clear_focus_in_hosted_content(subtree);
    let mut current = Some(Rc::clone(subtree));
    let mut host = subtree.as_ui_element().focus_host.borrow().clone();
    while let Some(element) = current {
        host = element.as_ui_element().focus_host.borrow().clone().or(host);
        current = element.visual_parent();
    }
    cleared | host.is_some_and(|host| host.clear_focus_in_subtree(subtree))
}

/// Finds the nearest coordinate host registered on `base`'s Visual ancestry.
fn coordinate_host(base: &UIElement) -> Option<Rc<dyn CoordinateHost>> {
    let mut current: Option<Rc<dyn UIElementExt>> = base
        .visual_parent
        .borrow()
        .as_ref()
        .and_then(|weak| weak.upgrade());
    let mut host: Option<Rc<dyn CoordinateHost>> = base.coordinate_host.borrow().clone();
    while let Some(element) = current {
        host = element
            .as_ui_element()
            .coordinate_host
            .borrow()
            .clone()
            .or(host);
        current = element.visual_parent();
    }
    host
}

/// Finds the nearest pointer-gesture host registered on `base`'s Visual ancestry.
fn pointer_gesture_host(base: &UIElement) -> Option<Rc<dyn PointerGestureHost>> {
    let mut current: Option<Rc<dyn UIElementExt>> = base
        .visual_parent
        .borrow()
        .as_ref()
        .and_then(|weak| weak.upgrade());
    let mut host: Option<Rc<dyn PointerGestureHost>> = base.pointer_gesture_host.borrow().clone();
    while let Some(element) = current {
        host = element
            .as_ui_element()
            .pointer_gesture_host
            .borrow()
            .clone()
            .or(host);
        current = element.visual_parent();
    }
    host
}

/// Finds the animation frame/runtime capability registered on the hosted tree root.
pub(crate) fn animation_frame_host(base: &UIElement) -> Option<Rc<dyn AnimationFrameHost>> {
    let mut current: Option<Rc<dyn UIElementExt>> = base
        .visual_parent
        .borrow()
        .as_ref()
        .and_then(|weak| weak.upgrade());
    let mut host = base.animation_frame_host.borrow().clone();
    while let Some(element) = current {
        host = element
            .as_ui_element()
            .animation_frame_host
            .borrow()
            .clone()
            .or(host);
        current = element.visual_parent();
    }
    host
}

/// Lifecycle state of a UI component during its creation, mount, unmount traversal, and teardown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComponentLifecycleState {
    #[default]
    Created,
    Mounted,
    Unmounting,
    Unmounted,
}

/// Whether a Visual remains renderable after its logical owner has removed it.
///
/// `Exiting` is deliberately orthogonal to [`ComponentLifecycleState`]: an exiting element is no
/// longer laid out, hit-testable, focusable, shortcut-active, or logically owned, but it remains in
/// the Visual collection until its transition completion removes and unmounts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VisualParticipation {
    #[default]
    Active,
    Exiting,
}

#[cfg(test)]
thread_local! {
    static UNMOUNT_SUBTREE_CALL_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn unmount_subtree_call_count() -> usize {
    UNMOUNT_SUBTREE_CALL_COUNT.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_unmount_subtree_call_count() {
    UNMOUNT_SUBTREE_CALL_COUNT.with(|c| c.set(0));
}

/// Recursively unmounts every descendant in the Visual tree rooted at `node` in child-first order,
/// invokes each node's unmount hooks (including generated Component lifecycle teardown, `on_unmount`,
/// and subscription cancellations), and detaches visual collections.
pub fn unmount_subtree(node: &Rc<dyn UIElementExt>) {
    #[cfg(test)]
    UNMOUNT_SUBTREE_CALL_COUNT.with(|c| c.set(c.get() + 1));
    if let Some(host) = pointer_gesture_host(node.as_ui_element()) {
        host.cancel_pointer_gesture_in_subtree(node);
    }
    // The host `node` is in notices that a focused element left its tree; it cannot see into the
    // hosts nested in `node`.
    clear_focus_in_hosted_content(node);
    let _teardown = TeardownScope::enter();
    unmount_subtree_inner(node);
}

thread_local! {
    /// Depth of active subtree teardowns on this UI thread. Collection clears performed while a
    /// subtree is being unmounted are teardown, not structural changes, and record no reflow intent.
    static TEARDOWN_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct TeardownScope;

impl TeardownScope {
    fn enter() -> Self {
        TEARDOWN_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self
    }
}

impl Drop for TeardownScope {
    fn drop(&mut self) {
        TEARDOWN_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Records the layout reflow intent of an effective structural change of `base`'s participation
/// set (`base` is the Visual collection owner, or the element whose visibility changed). The
/// transaction is read now, at mutation time: hosts may realize the layout after the closure ends.
pub(crate) fn record_layout_reflow_intent(base: &UIElement) {
    if TEARDOWN_DEPTH.with(Cell::get) > 0 {
        return;
    }
    let Some(host) = animation_frame_host(base) else {
        return;
    };
    let transaction = current_transaction();
    let animation = transaction
        .animation
        .filter(|animation| !transaction.disables_animations && !animation.is_immediate())
        .filter(|_| {
            !base
                .effective_environment()
                .get::<crate::environment::ReduceMotionEnvironment>()
        });
    let intent = match animation {
        Some(animation) => LayoutReflowIntent::Animate(animation),
        None => LayoutReflowIntent::Snap,
    };
    host.animation_runtime().record_layout_reflow_intent(intent);
}

/// The one local presentation transform every consumer composes inside the parent's arranged
/// offset: `T(layout reflow) * local_transform(base composed with transition)`. Render build/
/// reconcile, hit testing, and accessibility bounds all use this so they cannot drift apart.
pub(crate) fn effective_local_presentation_transform<T: UIElementExt + ?Sized>(
    elem: &T,
    size: Size,
) -> AffineTransform {
    let reflow = elem.as_ui_element().layout_reflow_translation.get();
    let local = local_transform(
        elem.presentation_visual_transform(),
        elem.transform_origin(),
        size,
    );
    if reflow == crate::base::Vector::default() {
        local
    } else {
        AffineTransform::translation(reflow.x, reflow.y).concat(&local)
    }
}

/// Moves a still-rendered child to the terminal state of an exit transition.
///
/// The caller is responsible for removing the child from its logical collection first. The
/// Visual parent edge is intentionally retained while the transition is running, then this helper
/// removes that edge and performs the normal exactly-once unmount traversal.
pub fn begin_exit(node: &Rc<dyn UIElementExt>) -> bool {
    let base = node.as_ui_element();
    if base.visual_participation.get() == VisualParticipation::Exiting {
        return false;
    }
    if let Some(host) = pointer_gesture_host(base) {
        host.cancel_pointer_gesture_in_subtree(node);
    }
    node.clear_focus_in_subtree();
    base.visual_participation.set(VisualParticipation::Exiting);
    // Participation is a Measure input. Mark the cache only: the retained arranged geometry stays
    // the transition baseline, which `invalidate_measure` would clear.
    crate::ui::layout_cache::mark_measure_invalid(base);
    node.request_accessibility_update();
    if let Some(parent) = node.visual_parent() {
        parent.as_ui_element().visual_collection.begin_exit(node);
    }
    node.invalidate_render();
    flush_interactive_relayout(node.as_ui_element());
    true
}

/// Completes an exit transition, removing the retained Visual and unmounting it once.
pub fn finish_exit(node: &Rc<dyn UIElementExt>) -> bool {
    if node.as_ui_element().visual_participation.get() != VisualParticipation::Exiting {
        return false;
    }
    node.as_ui_element().transition_opacity.set(1.0);
    node.as_ui_element()
        .transition_visual_transform
        .set(VisualTransform::IDENTITY);
    if let Some(parent) = node.visual_parent() {
        parent.as_ui_element().visual_collection.finish_exit(node);
    } else {
        *node.as_ui_element().visual_parent.borrow_mut() = None;
    }
    node.as_ui_element()
        .visual_participation
        .set(VisualParticipation::Active);
    node.request_accessibility_update();
    unmount_region_subtree(node);
    true
}

thread_local! {
    /// Depth of active dynamic-region teardowns (`unmount_region_subtree`) on this UI thread.
    static REGION_TEARDOWN_DEPTH: Cell<usize> = const { Cell::new(0) };
    /// The elements whose unmount is in progress, outermost first (Issue #360).
    static UNMOUNT_PATH: RefCell<Vec<*const ()>> = const { RefCell::new(Vec::new()) };
}

/// Cancels the pointer gesture and releases the focus held inside `node`'s subtree. Both hosts are
/// found through the Visual ancestry, so a control that takes an element out of the tree calls this
/// while the element is still in it.
#[doc(hidden)]
pub fn release_input_in_subtree(node: &Rc<dyn UIElementExt>) {
    if let Some(host) = pointer_gesture_host(node.as_ui_element()) {
        host.cancel_pointer_gesture_in_subtree(node);
    }
    clear_focus_in_subtree(node);
}

/// Tears down the content a dynamic region (`if`/`match`/`for`) removed. Unlike
/// [`unmount_subtree`], an element owned by a component as a view `let` element whose owner is
/// not being unmounted here is detached from the removed content and left mounted, so the owner
/// can place the same instance again when the region selects it (Issue #360).
#[doc(hidden)]
pub fn unmount_region_subtree(node: &Rc<dyn UIElementExt>) {
    REGION_TEARDOWN_DEPTH.with(|depth| depth.set(depth.get() + 1));
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            REGION_TEARDOWN_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
    let _leave = Leave;
    // The region removed the element itself: the slot has already taken it out of its host.
    clear_focus_in_hosted_content(node);
    if survives_region_teardown(node) {
        return;
    }
    unmount_subtree(node);
}

/// Records `owner` as the owner of the view `let` element `element` (Issue #360). A dynamic region
/// teardown then detaches `element` instead of unmounting it ([`unmount_region_subtree`]), and
/// `owner`'s own unmount also unmounts `element` when it is detached at that moment — outside the
/// subtree an ordinary teardown walks.
#[doc(hidden)]
pub fn set_view_let_owner(owner: &Rc<dyn UIElementExt>, element: &Rc<dyn UIElementExt>) {
    *element.as_ui_element().region_owner.borrow_mut() = Some(Rc::downgrade(owner));
    let element = Rc::downgrade(element);
    owner.add_unmount_hook(Box::new(move || {
        if let Some(element) = element.upgrade()
            && element.visual_parent().is_none()
        {
            unmount_subtree(&element);
        }
    }));
}

fn element_ptr(node: &Rc<dyn UIElementExt>) -> *const () {
    Rc::as_ptr(node) as *const ()
}

/// Whether `child` is a view `let` element that survives this region teardown: its owner is
/// alive and is not one of the elements being unmounted.
fn survives_region_teardown(child: &Rc<dyn UIElementExt>) -> bool {
    if REGION_TEARDOWN_DEPTH.with(Cell::get) == 0 {
        return false;
    }
    let owner = child.as_ui_element().region_owner.borrow().clone();
    let Some(owner) = owner.and_then(|owner| owner.upgrade()) else {
        return false;
    };
    let owner = element_ptr(&owner);
    !UNMOUNT_PATH.with(|path| path.borrow().contains(&owner))
}

fn unmount_subtree_inner(node: &Rc<dyn UIElementExt>) {
    if !node.begin_unmount() {
        return;
    }
    UNMOUNT_PATH.with(|path| path.borrow_mut().push(element_ptr(node)));
    struct Pop;
    impl Drop for Pop {
        fn drop(&mut self) {
            UNMOUNT_PATH.with(|path| {
                path.borrow_mut().pop();
            });
        }
    }
    let _pop = Pop;
    let children = node.visual_children();
    for child in &children {
        if survives_region_teardown(child) {
            // Detach only: the owner keeps the instance (and its subscriptions) for reuse.
            node.as_ui_element().visual_collection.remove(child);
            let logical_parent_is_node = child
                .parent()
                .is_some_and(|parent| element_ptr(&parent) == element_ptr(node));
            if logical_parent_is_node {
                *child.as_ui_element().parent.borrow_mut() = None;
            }
            continue;
        }
        unmount_subtree_inner(child);
    }
    node.unmount();
    node.as_ui_element().visual_collection.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::Vector;
    use crate::ui::testsupport::*;

    #[test]
    fn transition_overlay_composes_with_base_presentation_without_changing_target_state() {
        let leaf = native("leaf", size(10.0, 10.0));
        let base = leaf.as_ui_element();
        base.opacity.set(0.8);
        base.presentation_opacity.set(0.6);
        base.transition_opacity.set(0.5);
        base.presentation_visual_transform.set(VisualTransform {
            translation: Vector { x: 3.0, y: 4.0 },
            scale: 2.0,
            rotation: 0.0,
        });
        base.transition_visual_transform.set(VisualTransform {
            translation: Vector { x: 5.0, y: 6.0 },
            scale: 0.5,
            rotation: 0.0,
        });

        assert_eq!(leaf.opacity(), 0.8);
        assert_eq!(leaf.presentation_opacity(), 0.3);
        assert_eq!(
            leaf.presentation_visual_transform(),
            VisualTransform {
                translation: Vector { x: 13.0, y: 16.0 },
                scale: 1.0,
                rotation: 0.0,
            }
        );
    }

    #[test]
    fn unmount_cancels_pointer_gesture_before_teardown_and_clears_host() {
        struct RecordingPointerHost {
            events: Rc<RefCell<Vec<&'static str>>>,
        }

        impl PointerGestureHost for RecordingPointerHost {
            fn cancel_pointer_gesture_in_subtree(&self, _subtree: &Rc<dyn UIElementExt>) -> bool {
                self.events.borrow_mut().push("cancel");
                true
            }
        }

        let root = native("a", size(10.0, 20.0));
        let events = Rc::new(RefCell::new(Vec::new()));
        root.set_pointer_gesture_host(Some(Rc::new(RecordingPointerHost {
            events: Rc::clone(&events),
        })));
        let unmounted = Rc::clone(&events);
        root.add_unmount_hook(Box::new(move || unmounted.borrow_mut().push("unmount")));

        unmount_subtree(&root);

        assert_eq!(*events.borrow(), vec!["cancel", "unmount"]);
        assert!(root.as_ui_element().pointer_gesture_host.borrow().is_none());
    }

    #[test]
    fn invalidate_family_reaches_a_relayout_host_registered_on_the_root() {
        struct CountingHost {
            calls: Rc<RefCell<usize>>,
        }

        impl RelayoutHost for CountingHost {
            fn request_relayout(&self, _dirty_group_id: u64, _kind: InvalidationKind) {
                *self.calls.borrow_mut() += 1;
            }
        }

        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);

        let calls = Rc::new(RefCell::new(0));
        root.as_ui_element()
            .set_invalidate_host(Some(Rc::new(CountingHost {
                calls: Rc::clone(&calls),
            })));

        // Called from the *leaf*, not the root — must walk `parent()` up to find the registered host.
        leaf.invalidate();
        leaf.invalidate_arrange();
        leaf.invalidate_measure();
        assert_eq!(*calls.borrow(), 3);

        root.as_ui_element().set_invalidate_host(None);
        leaf.invalidate();
        assert_eq!(
            *calls.borrow(),
            3,
            "un-registering the host should make invalidate a no-op again"
        );
    }

    #[test]
    fn updating_during_layout_invalidates_without_asking_the_host() {
        struct CountingHost(Rc<Cell<usize>>);
        impl RelayoutHost for CountingHost {
            fn request_relayout(&self, _dirty_group_id: u64, _kind: InvalidationKind) {
                self.0.set(self.0.get() + 1);
            }
        }
        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        root.measure(size(100.0, 100.0));
        let calls = Rc::new(Cell::new(0));
        root.set_invalidate_host(Some(Rc::new(CountingHost(Rc::clone(&calls)))));

        update_during_layout(|| {
            update_during_layout(|| leaf.invalidate_measure());
            leaf.invalidate_measure();
        });
        assert_eq!(calls.get(), 0, "an inner update does not end the outer one");
        assert!(leaf.measured_size().is_none(), "still invalidated");

        let panicked = std::panic::catch_unwind(|| update_during_layout(|| panic!("update")));
        assert!(panicked.is_err());
        leaf.invalidate_measure();
        assert_eq!(calls.get(), 1, "requests resume after a panic");
    }

    #[test]
    fn coordinate_conversion_walks_to_the_host_registered_on_the_root() {
        struct OffsetCoordinateHost;

        impl CoordinateHost for OffsetCoordinateHost {
            fn root_to_screen(&self, point: Point) -> Option<Point> {
                Some(Point {
                    x: point.x + 100.0,
                    y: point.y + 200.0,
                })
            }

            fn screen_to_root(&self, point: Point) -> Option<Point> {
                Some(Point {
                    x: point.x - 100.0,
                    y: point.y - 200.0,
                })
            }
        }

        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        root.set_coordinate_host(Some(Rc::new(OffsetCoordinateHost)));

        let screen = leaf
            .root_to_screen(Point { x: 5.0, y: 7.0 })
            .expect("descendant must discover the root coordinate host");
        assert_eq!(screen, Point { x: 105.0, y: 207.0 });
        assert_eq!(leaf.screen_to_root(screen), Some(Point { x: 5.0, y: 7.0 }));

        root.set_coordinate_host(None);
        assert_eq!(leaf.root_to_screen(Point { x: 5.0, y: 7.0 }), None);
    }

    #[test]
    fn invalidate_on_an_unhosted_tree_is_a_no_op() {
        // No `RelayoutHost` registered anywhere on this tree — must not panic.
        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        leaf.invalidate();
        root.invalidate_arrange();
    }

    #[test]
    fn invalidate_arrange_and_measure_send_their_own_kind() {
        struct KindRecordingHost {
            kinds: Rc<RefCell<Vec<InvalidationKind>>>,
        }
        impl RelayoutHost for KindRecordingHost {
            fn request_relayout(&self, _dirty_group_id: u64, kind: InvalidationKind) {
                self.kinds.borrow_mut().push(kind);
            }
        }

        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        let kinds = Rc::new(RefCell::new(Vec::new()));
        root.as_ui_element()
            .set_invalidate_host(Some(Rc::new(KindRecordingHost {
                kinds: Rc::clone(&kinds),
            })));

        leaf.invalidate_render();
        leaf.invalidate_arrange();
        leaf.invalidate_measure();
        leaf.invalidate(); // still an `invalidate_arrange` alias, not `Render` — see its own doc comment

        assert_eq!(
            *kinds.borrow(),
            vec![
                InvalidationKind::Render,
                InvalidationKind::Arrange,
                InvalidationKind::Measure,
                InvalidationKind::Arrange,
            ]
        );
    }

    #[test]
    fn invalidation_trace_reports_the_producer_callsite() {
        let expected_line = line!() + 1;
        let trace = format_invalidation_trace(InvalidationKind::Measure, 417);

        assert!(trace.starts_with("[perf] invalidation_request kind=Measure group=417"));
        assert!(
            trace.contains("caller=crates/elwindui-core/src/ui/element.rs:"),
            "trace must use a repository-relative source path: {trace}"
        );
        assert!(
            trace.contains(&format!(":{expected_line}:")),
            "trace must report the producer callsite line, not the formatter line: {trace}"
        );
    }

    #[test]
    fn invalidate_render_leaves_measured_and_arranged_state_untouched() {
        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        // No host needed — `invalidate_render` clearing nothing is a property of the element
        // itself, independent of whether a host is registered to receive the request.
        let _ = root;

        leaf.as_ui_element().measured_size.set(Some(Size {
            width: 10.0,
            height: 20.0,
        }));
        leaf.as_ui_element().arranged_width.set(Some(10.0));
        leaf.as_ui_element().arranged_height.set(Some(20.0));
        leaf.as_ui_element()
            .arranged_offset
            .set(Some(Point { x: 0.0, y: 0.0 }));

        leaf.invalidate_render();

        assert!(leaf.as_ui_element().measured_size.get().is_some());
        assert!(leaf.as_ui_element().arranged_width.get().is_some());
        assert!(leaf.as_ui_element().arranged_height.get().is_some());
        assert!(leaf.as_ui_element().arranged_offset.get().is_some());
    }

    #[test]
    fn invalidation_kind_orders_render_weakest_and_measure_strongest() {
        assert!(InvalidationKind::Render < InvalidationKind::Arrange);
        assert!(InvalidationKind::Arrange < InvalidationKind::Measure);
        assert_eq!(
            InvalidationKind::Render.max(InvalidationKind::Measure),
            InvalidationKind::Measure
        );
    }

    #[test]
    fn setting_visibility_to_the_effective_value_is_a_no_op() {
        struct CountingHost {
            calls: Rc<RefCell<usize>>,
        }

        impl RelayoutHost for CountingHost {
            fn request_relayout(&self, _dirty_group_id: u64, _kind: InvalidationKind) {
                *self.calls.borrow_mut() += 1;
            }
        }

        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        let calls = Rc::new(RefCell::new(0));
        root.set_invalidate_host(Some(Rc::new(CountingHost {
            calls: Rc::clone(&calls),
        })));

        leaf.set_visibility(Visibility::Visible);
        assert_eq!(*calls.borrow(), 0);
        leaf.set_visibility(Visibility::Collapsed);
        assert_eq!(*calls.borrow(), 1);
        leaf.set_visibility(Visibility::Collapsed);
        assert_eq!(*calls.borrow(), 1);
        leaf.set_visibility(Visibility::Visible);
        assert_eq!(*calls.borrow(), 2);
    }

    #[test]
    fn setting_attached_property_if_changed_suppresses_equal_values() {
        struct CountingHost {
            calls: Rc<RefCell<usize>>,
        }

        impl RelayoutHost for CountingHost {
            fn request_relayout(&self, _dirty_group_id: u64, _kind: InvalidationKind) {
                *self.calls.borrow_mut() += 1;
            }
        }

        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        let calls = Rc::new(RefCell::new(0));
        root.set_invalidate_host(Some(Rc::new(CountingHost {
            calls: Rc::clone(&calls),
        })));

        // A change invalidates the child and the parent that consumes the attached value: two
        // requests, which the host coalesces into one pass.
        assert!(
            leaf.as_ui_element()
                .set_attached_if_changed("Grid", "row", 1i32)
        );
        assert_eq!(*calls.borrow(), 2);
        assert!(
            !leaf
                .as_ui_element()
                .set_attached_if_changed("Grid", "row", 1i32)
        );
        assert_eq!(*calls.borrow(), 2);
        assert!(
            leaf.as_ui_element()
                .set_attached_if_changed("Grid", "row", 2i32)
        );
        assert_eq!(*calls.borrow(), 4);
    }

    #[test]
    fn generic_attached_property_accepts_non_partial_eq_values() {
        #[derive(Clone)]
        struct NonComparable(u32);

        let leaf = native("a", size(10.0, 20.0));
        leaf.as_ui_element()
            .set_attached("TestOwner", "value", NonComparable(7));
        assert_eq!(
            leaf.as_ui_element()
                .get_attached("TestOwner", "value", NonComparable(0))
                .0,
            7
        );
    }

    #[test]
    fn effective_presentation_transform_is_the_plain_local_transform_without_reflow() {
        let leaf = native("leaf", size(20.0, 10.0));
        leaf.as_ui_element()
            .set_visual_transform(VisualTransform::new(Vector { x: 2.0, y: 3.0 }, 1.5, 0.3));
        let local = local_transform(
            leaf.presentation_visual_transform(),
            leaf.transform_origin(),
            size(20.0, 10.0),
        );
        assert_eq!(
            effective_local_presentation_transform(leaf.as_ref(), size(20.0, 10.0)),
            local
        );
        leaf.as_ui_element()
            .layout_reflow_translation
            .set(Vector { x: -4.0, y: 6.0 });
        assert_eq!(
            effective_local_presentation_transform(leaf.as_ref(), size(20.0, 10.0)),
            AffineTransform::translation(-4.0, 6.0).concat(&local)
        );
    }
}
