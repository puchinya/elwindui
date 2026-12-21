# Native peer design (Issue #313)

Related specifications: [`../../specs/ui_spec.md`](../../specs/ui_spec.md),
[`../../specs/dsl_spec.md`](../../specs/dsl_spec.md),
[`../../specs/macro_class_spec.md`](../../specs/macro_class_spec.md).
Related designs: [`native_control_design.md`](native_control_design.md),
[`ui_tree_design.md`](ui_tree_design.md),
[`component_lifecycle_design.md`](component_lifecycle_design.md) §4g/§4i/§4j,
[`rendering_design.md`](rendering_design.md).
Tracking: [#313](https://github.com/puchinya/elwindui/issues/313) (Core and WinUI3) and
[#316](https://github.com/puchinya/elwindui/issues/316) (AppKit, see D5). Status: **approved
architecture; the migration and its macOS host verification are complete**. Current state is in
`docs/status/`, not here.

## 1. Problem and target

Before #313, each native builtin exists twice. Core declares an interface with
`#[component(trait_only)] trait` (or `#[class(trait_only)]`), and WinUI3 and AppKit each declare a concrete
`struct_only` implementor. `Button` and `Window` also add `abi_props` so the backend constructor ABI can find
Core's property schema. The facade re-exports backend concrete types and their constructor ABIs. This
affects 19 builtins: `NativeControl`, `Button`, `Window`, `CheckBox`, `RadioButton`, `Slider`,
`ToggleSwitch`, `TextBox`, `TextArea`, `PasswordBox`, `Dropdown`, `DropdownItem`, `Menu`, `MenuBar`,
`MenuItem`, `MenuBarItem`, `ScrollView`, `TabView` and `TabViewItem`.

Target: **Core declares each native builtin once, as an ordinary concrete Component.** A backend implements
only a *peer*: a native object that follows a Core-defined Rust trait. Backend peers are created through a
factory that the backend registers. The `trait_only`, `struct_only` and `abi_props` modes are then removed.

Invariants kept from the existing design:

- Core has no dependency on a backend crate and no `#[cfg(target_os = ..)]` control implementation.
- The `Rc` Visual tree, weak parent links and `Window`-is-not-a-`UIElement` stay as they are.
- `try_as_native_control() -> Option<&dyn Any>` and `record_group_commands<H>` /
  `RenderTree::{new, reconcile}<H>` in `ui/engine.rs` stay unchanged. These are the real implementation of
  what older docs call `collect_render_items<H>`.
- Native handles are never public DSL constructor arguments.
- Self-drawn Core types (`VerticalLayout`, `TextBlock`, `Shape`, custom controls, etc.) do not get peers.

## 2. Decisions (user-approved 2026-11-19)

| # | Decision |
|---|---|
| D1 | Peers are created **lazily at mount**. Construction stores only Core logical state. `Window` realizes on first `show()` or first operation that needs native state. |
| D2 | The peer contract uses **typed per-control Rust traits**: a common `NativePeer` plus `ButtonPeer`, `TextBoxPeer`, etc. A generic property-key mapper is rejected. |
| D3 | A missing factory, the wrong thread, or an unsupported backend/control causes a **diagnostic panic**. There is no silent fallback. Native backend init failure stays `elwindui::init() -> Result`. |
| D4 | Delivery is **staged PRs under #313**, with no child Issues. Partial PRs use `Refs #313`; the final removal PR uses `Closes #313`. |
| D5 | **Scope amendment (user decision 2026-11-20):** AppKit completion, macOS compilation, macOS host E2E and AppKit-specific safety fixes move to [#316](https://github.com/puchinya/elwindui/issues/316). #313 owns the Core contract, WinUI3 and the mode removal, and closes without a macOS run. #313 stages still keep the AppKit sources in line with each Core contract change, so the Core contract stays backend-independent, but #313 itself did not verify them: it recorded AppKit results as **DEFERRED → #316**, never PASS. #316 has since verified them on a macOS host. This overrides the earlier "both backends" wording in §9 and §10. |

## 3. Module layout and dependency DAG

```text
elwindui-macros  <-  elwindui-core  <-  elwindui-backend-{winui3,appkit,gtk4}  <-  elwindui (facade)
                     ui::native            native_ui::*Peer impls + Factory
                     ui::controls::*       (no public Component structs)
```

- `elwindui_core::ui::native` (new) owns the peer traits, `NativePeerFactory`, the registry and the
  diagnostic helpers.
- `elwindui_core::ui::controls::*` owns the concrete Component structs. They are written as class-backed
  `#[component] struct` + `#[component] impl` (the PR #312 form), with `#[prop]`/`#[content]` declared once.
- Backends keep `native_ui` (now peer implementations), `inner`, `host`, `render` and `ffi`. The
  `native_ui -> inner -> host -> render -> ffi` layering is unchanged.
- The facade `elwindui::ui` re-exports Core's controls and constructor ABIs (`__elwindui_ctor_*`) from Core.
  It stops glob-re-exporting backend `native_ui`. Backend-specific `application`, `platform` and the
  `backend` alias stay as they are.

## 4. Peer contract

```rust
// elwindui_core::ui::native (control-specific traits are added per stage PR)
pub trait NativePeer {
    /// Type-erased native handle for render/host reconciliation (backend `AnyView`).
    fn handle(&self) -> &dyn Any;
    fn measure(&self, available: Size) -> Size;
    fn apply_background(&self, background: Option<&Brush>) -> bool; // false = native failure
    fn set_tooltip(&self, tooltip: Option<&str>);
    fn supports_text_style(&self) -> bool;
    fn apply_text_style(&self, style: &CascadedTextStyle) -> bool;  // false = retry later
    /// Re-push the text style on every measure (AppKit `NSButton` loses attributed titles).
    fn refresh_text_style_on_measure(&self) -> bool { false }
    /// Detach native targets/subscriptions. Idempotent. After it, no callback may reach Core.
    fn dispose(&self) {}
}

pub trait ButtonPeer: NativePeer {
    fn set_text(&self, text: &str);
    fn set_enabled(&self, enabled: bool);
    fn set_role(&self, role: ButtonRole);
    fn set_is_default(&self, is_default: bool);
    fn set_on_click(&self, callback: Option<Box<dyn Fn()>>);
}
// TextBoxPeer, CheckBoxPeer, ... DropdownPeer, ScrollViewPeer, TabViewPeer, WindowPeer
// MenuItemPeer, MenuPeer, MenuBarItemPeer, MenuBarPeer (not NativePeer: no measure/handle)
```

Rules:

- `NativePeer` covers only the existing `NativeControl` surface (background, tooltip, text style, measure,
  handle, dispose). Accessibility semantics stay Core-owned intrinsic semantics on `UIElement`; the
  backend host projects them as before, so peers have no accessibility method. Control-specific traits add only that control's public properties and
  OS→Core notifications.
- Peer traits are plain Rust traits, not `#[component(trait_only)]`. They are `pub` in `elwindui-core` only
  because backends live in other crates. They are a backend-implementer surface, not a DSL surface.
- Each peer setter receives the **Core logical value**. Theme, semantic brush and text-style resolution
  stay in Core; backends only translate values to native ones.
- Natural size comes from `NativePeer::measure`. Arrange still applies bounds through host reconciliation.

### 4.1 Factory and registry

```rust
pub trait NativePeerFactory {
    fn backend_name(&self) -> &'static str;
    fn create_button(&self) -> Rc<dyn ButtonPeer> { unsupported(self.backend_name(), "Button") }
    // one method per peer kind; default bodies panic via `unsupported`
    fn create_window(&self, owner: WindowPeerOwner) -> Rc<dyn WindowPeer> { unsupported(..) }
}
pub fn register_native_peer_factory(factory: Rc<dyn NativePeerFactory>);
pub fn clear_native_peer_factory();
pub fn has_native_peer_factory() -> bool;
/// Panics with the D3 diagnostic when this thread has no factory.
pub fn create_native_peer<R>(control: &'static str, create: impl FnOnce(&dyn NativePeerFactory) -> R) -> R;
```

- The registry is a **UI-thread thread-local**, following the `graphics/text.rs` `TEXT_BACKEND` precedent.
  The backend's `init()` registers its factory on the thread that calls `elwindui::init()`. A thread that
  never registered sees "no factory".
- Re-registration replaces the factory for that thread. This is allowed for tests and must not happen in
  production. Peers that already exist keep the factory that created them.
- Multiple Windows on the UI thread share the one factory.
- Tests isolate by registering a mock factory per test thread (libtest runs each test on its own thread).
- GTK4 registers a factory that overrides no `create_*` method, so every realization panics with an
  explicit "unsupported" diagnostic.

### 4.2 Failure boundary (D3)

| Condition | Behavior |
|---|---|
| Realization with no factory on this thread (before `init()`, or wrong thread) | `panic!` naming the control type, the thread id and "call elwindui::init() on the UI thread first" |
| Factory does not support the control | `panic!` naming the backend and control (`unsupported`) |
| Native object creation fails inside the backend | The backend panics with the native error (HRESULT / ObjC exception text). No retry, no fallback peer |
| Native backend initialization fails | Unchanged: `elwindui::init()` returns `Err(InitError)` and registers no factory |

Construction never panics for these reasons, because construction never touches the factory (D1).
Core-only unit tests can therefore build controls without any factory, as long as they are not mounted
into a host.

## 5. Core Component storage and data flow

- `NativeControl` becomes `#[component(inherits UIElement, abstract_class)] struct NativeControl` with
  `#[prop] background`, `#[prop] tooltip`, a private `peer: OnceCell<Rc<dyn NativePeer>>` (set at most
  once, which also lets `try_as_native_control` return a borrow of the handle) and
  `self_weak: Weak<dyn NativeControlExt>` captured from `__self_weak` in `construct`.
- `NativeControl::construct(peer: Option<Rc<dyn NativePeer>>)` is internal (no constructor inputs).
  `None` is the lazy path, used by every builtin. `Some(peer)` installs an already-created peer; no
  builtin uses it since the migration completed.
- Realization reaches the most-derived control's `#[doc(hidden)] #[overridable]` hooks
  `__create_native_peer` and `__initialize_native_peer` (§6) through `self_weak`, because a method running
  on the base storage cannot dispatch to an override by itself.
- Each concrete control stores its own typed slot, for example `peer: RefCell<Option<Rc<dyn ButtonPeer>>>`.
  At realization it gives the same `Rc` (upcast) to the `NativeControl` slot. There is exactly one logical
  peer per Component.
- **Setter flow (one path per property):** Core setter → store the logical value → if a peer exists, push
  the value to the peer → invalidate measure where the property affects size. Clearing a property pushes
  the cleared or PlatformDefault value. Props without a native effect never reach the peer.
- **Push failure:** a peer method that can fail natively reports it with a `bool` (`apply_background`,
  `apply_text_style`). Core never records a rejected value as applied. It keeps the logical value pending
  and pushes the current logical value again at the start of every later measure pass until the peer
  returns `true`. A newer set/clear replaces the pending value. Measure does not invalidate itself to force
  a retry, so a permanently failing native call costs one call per layout pass and never loops. Peer
  methods returning `()` are fire-and-forget: a native failure there is logged or ignored by the backend.
  The result of a push that a reentrant push superseded is never recorded (§6, last write wins).
- **Two-way properties (OS→Core):** the peer reports through a callback that Core installed at
  realization. Core compares with the stored value. If the value changed, Core stores it and raises the
  `on_change`/binding notification once. Core does not push it back to the peer, so there is no echo.
  A programmatic setter pushes to the peer and does not raise the OS change notification. A backend whose
  native widget fires a change event for programmatic sets must suppress it.
- **Routed events:** a native activation (for example a Button click, or a UIA/AX `Activate` action) calls
  the Core-installed callback once. That callback dispatches the routed event (`dispatch_routed(.., "on_click", ..)`).
  User `#[routed] on_click` handlers stay on the Core routed-event table (`register_routed_handler`).
- `try_as_native_control` on `NativeControl` returns `peer.handle()` when the peer is realized, and `None`
  otherwise. `record_group_commands<H>` keeps its `downcast_ref::<H>()`. A wrong `H` stays a silent
  non-match there, which is current behavior. A peer whose `handle()` is not the backend's `AnyView`
  is a backend bug and is covered by a debug assertion in the backend host.

## 6. Lifecycle and ownership

```text
Created --mount (host bindings installed)--> Realized --unmount--> Realized(detached) --remount--> (same peer)
   |                                              |
   +--------------------- Drop ------------------+--> dispose() (exactly once)
```

- **Realization entry** is the idempotent `NativeControlExt::__native_peer()`, called at the start of
  `measure_override` and `try_as_native_control`. Both run only for a control that takes part in hosted
  layout or render collection, i.e. a mounted control under a backend host, so this is D1's "at mount"
  realization without a separate mount hook. A mount hook was rejected because Visual-parent attach also
  happens in host-less trees (Core unit tests, detached subtrees), which would then need a factory.
  The backend `__IntoAnyView::into_any_view` (below) also realizes, because it hands the handle out.
- **Realization is a fixed two-phase protocol**, run once by `__native_peer()`:
  1. `owner.__create_native_peer()` (most-derived override) calls the factory `create_*` and records the
     typed peer in the control's own `OnceCell`. It pushes no state and installs no callback.
  2. `NativeControl` stores the upcast peer in its `OnceCell` and pushes the base logical state
     (`background`, then `tooltip`). The text style is pull-based and is pushed by the same measure pass.
  3. `owner.__initialize_native_peer()` (most-derived override, default no-op) pushes the control's own
     logical state, then installs OS→Core callbacks **last**.

  Accessibility semantics are Core-owned and need no push. The caller (measure or render collection)
  continues with the realized peer.
- **Reentrancy during realization:** both `OnceCell`s are set before any state is pushed. A setter that
  runs reentrantly during steps 2–3 stores its value and pushes straight to the peer; the last-write-wins
  rules below apply. A reentrant `__native_peer()` returns the installed peer and never creates
  another or re-runs initialization. No OS event reaches Core before step 3 finishes, because the
  callbacks are installed last. A panic inside realization is a fatal UI-thread error and is not
  recoverable. `__native_peer()` holds the owner strongly (upgraded `self_weak`) for the whole protocol.
- **Unmount** detaches the native widget from its host (host reconciliation) but **keeps the peer**.
  Remount, show/hide, Collapsed/inactive and TabView page deactivation never re-create a peer.
- **Drop** of the Core Component calls `dispose()` once, which unregisters native targets and
  callback-registry entries. Dropping the peer `Rc` then releases the native object.
- **No ownership cycles:** every callback that Core gives a peer captures `Weak<Self>` (from
  `__self_weak`), never `Rc`. After the owner drops, `upgrade()` fails and the callback is a no-op. A
  native event that arrives after `dispose()` is dropped by the backend (the registry entry is gone) and
  by Core (failed upgrade). This replaces the current Button `on_constructed`, which captures `owner_rc()`
  strongly and, on WinUI3, never unregisters its global UI-callback entry.
- **In-flight callbacks:** a Core callback upgrades its `Weak` **before** anything else, including a
  user `set_on_click`-style override, and keeps that strong reference until it returns. A stale callback
  therefore runs nothing, and a handler that removes the control from its tree cannot drop it mid-dispatch.
  The drop (and `dispose()`) happens once the callback returns. Backends must keep the dispatched closure
  and the native object that dispatches it alive for the duration of the call, even when `dispose()` runs
  reentrantly. WinUI3 already does this: `invoke_ui_event_callback` and the click dispatcher clone the
  `Rc` before calling it. On AppKit, `ButtonTarget::perform` retains the target for the duration of
  its ivar callback (verified on a macOS host in #316). A permanent strong cycle to the Core owner stays forbidden.
- **Replaced native registrations** are released when they are replaced, not only at `dispose()`. For
  example, the WinUI3 Enter accelerator's callback entry is unregistered when `is_default` toggles, so
  repeated toggling keeps the callback registry at a constant size.
- **Reentrancy:** Core never holds a `RefCell` borrow across a peer call or a user callback, including a
  temporary borrow inside the condition that guards the call: a comparison against cached state is
  computed in its own statement first. Peer callbacks borrow, clone what they need, release the borrow,
  then dispatch. The existing TabView select discipline applies to all peers.
- **Last write wins (reentrant setters).** A peer may synchronously re-enter a Core setter while a push
  is in flight (outer push of A, inner push of B). Core guarantees the following without assuming in
  which order the two native calls complete:
  1. **Logical state** is the value stored last (B): every setter stores before it pushes.
  2. **Owner-side derived state** (accessibility label and `disabled`, layout invalidation) is computed
     from the stored logical value after the peer call returns, never from the setter's argument. After
     the outer `set_text(A)` returns, the label is B. After the outer `set_enabled(true)` returns with a
     reentrant `set_enabled(false)`, `disabled` is `true`.
  3. **Results of fallible pushes are versioned.** Each control keeps a generation counter per fallible
     property (`background`, text style). A push increments it before calling the peer and remembers its
     own value. When the call returns, the result is recorded (`background_pending`, the applied
     text-style cache) only if the counter is unchanged. Otherwise the result is stale: it is discarded
     and the property is marked dirty instead (`background_pending = true`, applied text-style cache
     cleared), because the stale outer native call may have completed after the newer one. A text-style
     cache invalidation (for example `reapply_text_style`) also increments the counter.
  4. **Convergence:** the next measure pass re-pushes the newest logical value once. The setter that ran
     reentrantly has already invalidated layout, so that pass is scheduled. With no further reentrancy
     the counter is stable on that pass and the state settles, so this never loops.

  Fire-and-forget pushes (`set_text`, `set_enabled`, `set_tooltip`, ...) return no result and need no
  generation. Their native final value after a reentrant overlap is the backend's responsibility: a
  backend whose native call can raise a synchronous event must finish its own native write before it
  dispatches that event.

  Required Core mock tests (a mock peer that re-enters synchronously):
  - `apply_background(A)` → `set_background(B)` → `apply(B) = false` → `apply(A) = true`: B stays pending
    and is re-pushed on the next measure pass, after which the state settles.
  - `apply_text_style` re-enters a style change and `set_text`: no panic, the newest style is the last one
    pushed after the next measure pass, and the cache then settles.
  - A peer `set_text(A)` that re-enters `set_text(B)` leaves label = B. A peer `set_enabled(true)` that
    re-enters `set_enabled(false)` leaves `disabled = true`.

## 7. Window

- `Window` stays a non-`UIElement` root. Core owns the concrete root class `Window`
  (`#[component] struct Window` with no `inherits`) holding the title, menu bar, content, transparency,
  always-on-top, one-time initial bounds and both lifecycle handlers as logical state, plus
  `peer: OnceCell<Rc<dyn WindowPeer>>`. Its `#[prop]`/`#[content]` schema and `__elwindui_ctor_Window`
  are declared once in Core. Backends no longer declare a public `Window` type.
- A root class's reflexive accessor is `as_ui_element` for every root class (not only `UIElement`).
  The class macro also emits it as an inherent method on the root, so a generated
  `component X inherits Window` resolves `as_window()` without `WindowExt` in scope.
- `WindowPeer` (`elwindui_core::ui::native`) is a separate trait, not a `NativePeer`: `show`, `hide`,
  `close`, `activate`, `close_active_popup`, `set_title`, `set_menu_bar`, `set_content`,
  `set_transparent`, `set_always_on_top`, the four bounds getters and setters, `set_bounds` (default:
  the four edges in turn), `set_close_request_handler`, `set_bounds_changed_handler`,
  `configure_floating_title` (default `Ok(())`, used by Docking) and `dispose`.
  `NativePeerFactory::create_window(owner: Weak<dyn WindowExt>)` creates it; `owner` is the most-derived
  Window (`__self_weak`), and the default body reports `Window` unsupported.
- `set_menu_bar` takes the realized `Rc<dyn MenuBarPeer>` (§7c): Core realizes the `MenuBar` when it
  pushes it, and the backend downcasts the peer to its own menu-bar peer. `set_content` takes the
  element directly (no `Option`): Core never clears a Window's content today.
- **Realization** happens once, on the first of: `show()`; `set_content()`; a bounds getter whose value
  was never set logically; `__configure_floating_title()`. `set_content` realizes because hosting the
  content installs the native host services (focus, accessibility, invalidation and shortcut
  collection) that the content's mount relies on; this keeps the pre-#313 timing for generated
  Windows, which set their content before `mount()`. A bare `Window::new()` without content stays
  backend-free until shown. Before realization, getters return the logical values and `hide`, `close`,
  `activate` and `unmount_override` do nothing (an unrealized Window has no native window).
- **Realization order** follows §6: create through the factory, push the logical state (title, menu
  bar, transparency, always-on-top, the bounds edges that were set, then content), then install the
  close-request and bounds-changed handlers **last**. Values are cloned out of their `RefCell`s before
  each peer call.
- **Unset vs explicit values:** the title is `Option<String>`. An unset title is never pushed, so the
  platform's default title stays. An explicit `set_title("")` is pushed like any other value. Bounds
  edges are pushed only when set.
- **Bounds the native window cannot take yet:** a backend whose native bounds API can be temporarily
  unavailable must not drop a pushed edge. The WinUI3 peer keeps edges requested while `AppWindow` is
  unavailable (or whose native call failed) pending. Its getters report the pending value, and it
  applies them in one `MoveAndResize` as soon as `AppWindow` is available, at the latest in `show()`
  before and again after `Activate()`. Each request bumps a generation counter; a flush clears the pending edges
  only if no request re-entered while its `MoveAndResize` was in flight (`AppWindow.Changed` can run
  the bounds handler synchronously), so a stale success never discards a newer request (§6). AppKit's `NSWindow` always exists, so it needs no pending
  state.
- `WindowLifecycleHost` stays a Core trait and is implemented by Core `Window`: each handler is stored
  logically and pushed to the peer when realized. The close-request contract (§4i) is unchanged: a
  `Weak` owner, `bool` = accepted or owner gone, mount installs the handler after chaining, and unmount
  clears it before chaining. **Drop** of Core `Window` calls `WindowPeer::dispose()` once, which clears
  both handlers so no native close or bounds event reaches Core afterwards.
- The retention registry stays backend-local (§4j). The backend's `app::retain_window` upgrades the
  `owner` on first show and releases it on native close. The WinUI3 `framework_initiated_close`
  reentrancy guard and the AppKit `windowShouldClose:`/`windowWillClose:` split stay in the backend
  `WindowPeer` (`InnerWindow`).
- Docking floating hosts use Core `Window` with the `#[doc(hidden)]` hooks `__set_bounds` (one native
  operation where the backend overrides `WindowPeer::set_bounds`) and `__configure_floating_title`.
- Generated host-composition Windows keep `#[overrides] show/hide/close/mount_override/unmount_override`
  and now chain to Core `Window` (an ordinary class-backed base) instead of a backend `struct_only`.
- Tests: a Core mock `WindowPeer` that models the retention registry covers realization once with state
  before handlers, `set_content` realization, first-show retention and caller drop, hide and re-show,
  never-shown close, native close through the `Weak` handler (accepted, released once, reentrant
  close), a handler whose owner is gone (`false`), popup teardown before handler clearing, `dispose`
  once, and the unsupported/no-backend panics. The WinUI3 hosted XAML regression covers retention, hide,
  re-show and close on the real AppWindow. The AppKit peer was verified on a macOS
  host in #316 (D5).

## 7b. Simple input controls (stage ③)

- `CheckBox`, `RadioButton`, `Slider`, `ToggleSwitch`, `TextBox`, `TextArea` and `PasswordBox` are
  Core concrete Components (`#[component(inherits NativeControl, sealed)]`). Each has its own typed
  peer (`CheckBoxPeer`, `RadioButtonPeer`, `SliderPeer`, `ToggleSwitchPeer`, `TextBoxPeer`,
  `TextAreaPeer`, `PasswordBoxPeer`) and a `NativePeerFactory::create_*` method. Their `#[prop]` schemas,
  constructor ABIs and accessibility semantics live only in Core; the backends keep only `pub(crate)`
  peers over their existing `Inner*` widgets.
- Realization follows §6. Phase 3 pushes the control state (a slider's range before its value, a text
  field's attributes before its text), then installs the native callbacks last, each built by
  `weak_native_callback` (a `Weak` node, upgraded for the whole call, downcast to the sealed control).
  `dispose()` replaces every callback with a no-op.
- **Backend callback ownership:** every native-event registration an `Inner*` input widget makes is
  owned by that widget (WinUI3: `UiCallbackRegistryOwner`), so dropping the peer returns the callback
  registries to their baseline. The widget invokes its callback slot by cloning the `Rc` out and
  releasing the borrow first, because the callback may release the last owner, whose `dispose()`
  replaces that same slot. AppKit targets and delegates retain themselves for the duration of the call
  (`_in_flight`), like `ButtonTarget::perform`. The WinUI3 hosted test releases each peer from inside
  its own native event and checks the registry baseline and stale-event no-op (AppKit: #316).
- **Two-way (§5):** a programmatic setter stores, pushes and updates semantics without notifying. A
  native change callback compares with the stored value; an equal value is an echo and is dropped,
  otherwise Core stores it, updates semantics and notifies once without pushing it back. An
  accessibility action that changes the value (CheckBox/ToggleSwitch `Activate`, Slider
  `SetValue`/`Increment`/`Decrement`, RadioButton `Activate`/`Select`, TextBox/TextArea `SetText`) is a
  user change: it pushes to the widget and notifies once if the value changed.
- **Slider accessibility:** `SetValue`/`Increment`/`Decrement` clamp the requested value to the current
  `min..=max` (as the widget clamps a drag; NaN lands on a bound) before comparing. An unchanged result
  (`SetValue(current)`, `Increment` at `max`, `Decrement` at `min`) pushes and notifies nothing, so the
  logical value, the accessibility range and the notified value never leave the range.
- **Slider step (#321):** Core owns the step rule (`ui_spec.md` Slider `step`). A step is valid only
  when finite and positive; otherwise the slider is continuous. `snap(v)` rounds `v` onto
  `low + k × step` (`low`/`high` = the smaller/larger of `min`/`max`), keeps it inside `low..=high`, and
  prefers `high` when that is nearer, so an uneven `max` stays reachable. Only user changes snap:
  - A native change reported by the peer is snapped. When the snapped value differs from the report,
    Core pushes it back with `set_value` (programmatic, no echo), like the CheckBox `Indeterminate`
    correction. The two-way rule then compares the snapped value with the stored one.
  - Accessibility `SetValue(v)` applies `snap(v)`; `Increment`/`Decrement` apply `snap(value ± d)`
    with `d` = step (1 when continuous).
  - Programmatic `set_value` and `set_step` never change the stored value.
  - `SliderPeer::set_step(Option<f32>)` receives only a normalized step (invalid values as `None`),
    pushed after the range and before the value. Peers only tune native feel. WinUI3 sets
    `StepFrequency`/`SmallChange` to the step; when continuous it sets `StepFrequency` to 1/10000 of
    the range (overriding the toolkit default of 1, which snapped every 0..1 slider to its ends) and
    keeps `SmallChange` = 1, and it recomputes these when `min`/`max` change. AppKit (`NSSlider`) has
    no step API: pointer changes rely on Core's correction, and while a step is set its keyboard
    commands (`moveRight:`/`moveUp:`/`moveLeft:`/`moveDown:`) move by exactly one step, like
    WinUI3's `SmallChange` (#341); a continuous slider keeps the native increment.
  - The accessibility `ValueRange.step` exposes the valid step.
- **CheckBox from `Indeterminate`:** a user click on a box showing `Indeterminate` lands on `Checked`
  (`ui_spec.md`). Core enforces it in the change callback: whatever state the toolkit's own cycle
  reports (WinUI3's three-state cycle reports `Unchecked`), Core stores `Checked`, pushes it back to
  the widget once and notifies once.
- **RadioButton groups** are owned by Core in one per-UI-thread registry of `Weak` members. A selection
  checks the button, unchecks the other live members of its group, and notifies only the members whose
  state changed. The peer only displays state and reports activation. Changing `group` moves the
  registration: the button leaves its previous group's list (and an empty group is removed), is never
  registered twice, and `""` leaves every group. A checked button that joins a group keeps its check and
  unchecks the group's checked member, like `set_checked(true)`, so a group never shows two checks.
  A change callback may re-enter and select another member (§6 last-write-wins). The outer selection
  then stops: it unchecks no further members once its own button has been unchecked, and it sends no
  `on_change(true)` for a button that is no longer checked, so each member's last notification matches
  its final state.
- **TextBox submit:** the peer's `on_submit` (Enter) dispatches the routed `on_key_down` with
  `Key::Enter` from the TextBox node. The WinUI3 peer registers its `KeyDown` handler once and stores
  the callback in a slot, so replacing or clearing it never adds a native handler.
- **Platform defaults:** values the author never set are not pushed: `TextBox::text_alignment` and
  `PasswordBox::reveal_enabled` are `Option`s, so the platform default stays until set.
- **PasswordBox** never exposes the value: no accessibility `value`, no logging (the mock records only
  the length), and content-free assertion messages.
- AppKit differences stay in the peer: `CheckBox`/`RadioButton` (`NSButton`s) re-push the text style
  on every measure (`refresh_text_style_on_measure`), and `TextArea` measures through its
  `NSScrollView`-hosted text view. Both were verified on a macOS host in #316 (D5).

## 7c. Containers and menus (stage ④)

- `Dropdown`, `ScrollView` and `TabView` are Core-owned Components that inherit `NativeControl`, with
  typed peers `DropdownPeer`, `ScrollViewPeer` and `TabViewPeer`. `DropdownItem`, `TabViewItem`,
  `Menu`, `MenuItem`, `MenuBar` and `MenuBarItem` are Core-owned Components without a `UIElement`
  base. All of them are `sealed`; the old backend types and their `struct_only` implementors are gone.
- **Item lists are Core state.** `Dropdown::items`, `TabView::children`, `Menu::items` and
  `MenuBar::items` are `ChildList`s on the Core type, and the Core type implements `ListExt`. Every
  list change pushes the **full ordered list** to a realized peer; the peer reconciles by identity and
  the native list always ends in the pushed order (an insertion before a kept entry and a reorder
  included). A peer whose native list can only append and remove uses Core's
  `reconcile_ordered_peers`: kept entries stay untouched while new ones only need appending;
  otherwise every entry is removed and re-added in order.
- **An item appears at most once in a list** (`ui_spec.md` item-list rules), because a native entry
  cannot be in two places. `Menu`, `MenuBar` and `TabView` check this with
  `ChildList::assert_absent` (`add`/`insert`) and `assert_distinct_items` (`TabView::set_children`)
  before any change, and panic with a diagnostic naming the list. `reconcile_ordered_peers` still never
  slices out of range for a list that breaks the rule: it takes the full-rebuild path.
- **Dropdown:** realization pushes the item texts, the selected index, `enabled`, then the change
  callback last. Every list change pushes the texts and then the stored selection, because a rebuilt
  native list loses it. A user selection follows the §5 two-way rule: an echo of the stored index is
  dropped; a new index is stored, becomes the accessibility `value` (the selected item's text) and is
  notified once. `DropdownItem` has no peer: its `text` is read when the list is pushed.
- **ScrollView:** Core keeps `content` and both scroll axes (vertical only by default). Realization
  pushes the axes, then the stored content. `ScrollViewPeer::set_content(content, owner)` hosts the
  content in the backend's nested tree host, which owns the hosted-content lifecycle (replacing content
  retires the previous tree first; reentrant requests keep the newest). Core installs one unmount hook
  at construction that calls `peer.unmount_content()` when a peer exists, so an unrealized ScrollView
  hosts and retires nothing.
- **TabView:** Core owns the item list, `selected_index` and the **selection policy** after a removal
  (`ui_spec.md` TabView): the selected tab survives by identity; if it was removed, the tab now at its
  index is selected, or the new last tab. `TabViewPeer::set_items(items, owner)` reconciles tabs by
  `Rc::as_ptr` identity: removed tabs retire their content (popup, unmount, native detach) before their
  native tab is removed, new tabs get a content host for the item's content, kept tabs are **moved** to
  their pushed position with their own content host (a reorder never retires or re-hosts content), and
  every tab's header is refreshed. After the list, Core pushes the stored selection. Native TabView
  has no add/close affordance (Issue #334); `CustomTabView` owns those requests.
  - A list change made reentrantly from inside `set_items` (a content `on_unmount` hook) only updates
    Core's list and the peer's pending list; the peer repeats its diff until no newer list arrived, and
    only the **outermost** Core push applies the final selection (§6 last-write-wins).
  - Core reports a selection change to `on_select` (shared with the `selected_index` binding write-back)
    exactly once, after the change completes, by comparing with the last reported index. A programmatic
    `set_selected_index` updates that index and is not reported.
  - A user selection is shown by the peer first (it activates that tab's content host), then reported;
    an echo of the stored index is dropped. A peer never reports a selection its own structural or
    programmatic change made the native control choose. Header changes of a displayed item are
    forwarded through a `Weak` listener to `set_tab_header`.
  - Core installs the same kind of unmount hook as ScrollView, calling `peer.unmount_content()`.
- **Menus:** `MenuItemPeer`, `MenuPeer`, `MenuBarItemPeer` and `MenuBarPeer` are not `NativePeer`s (no
  measure or handle). A menu object is realized on demand, the first time a backend presents it
  natively, through `__menu_peer_of` / `__menu_bar_peer_of`: a realized `Window` pushing its menu bar,
  or a native context menu. Realizing a menu realizes each item's peer once; a `MenuItem` has at most one
  peer and that peer is attached to at most one native parent (see the single-parent lease below).
  Custom-rendered context menus read the logical state and never realize a peer, so they need no
  backend. A native activation calls Core's `MenuItem::select` through a `Weak` callback; dropping a
  `MenuItem` disposes its peer.
- **Single-parent lease (Issue #323):** a `MenuItem` belongs to at most one `Menu`, a `MenuBarItem` to at
  most one `MenuBar`, a `TabViewItem` to at most one `TabView` (`ui_spec.md` §9). The item holds a Core
  `Weak` to its owner (no strong cycle, a dropped owner frees the lease). `add`/`insert`/`set_children`
  check the lease before any list, listener, selection or native change (`set_children` checks every
  new item first and rejects the whole call), then claim it; the check does not depend on whether a
  peer exists. `remove`/`remove_at`/`clear` release the lease only after the list push has detached the
  native entry or retired the tab content, and only for an item the owner still holds and that is
  absent from the final list, so a reentrant push cannot hand it to another parent mid-sync. A
  `TabView` removal made reentrantly from a content unmount hook only parks the removed tab: a
  backend may merely queue that nested list (WinUI 3 `TabViewState::rebuild`), so parked tabs are
  released when the TabView's outermost list push returns. A removed `TabViewItem` also loses its
  change listener; kept items keep theirs. Unmount does not release a
  lease. This is a structural ownership rule, not a per-parent peer: no proxy peers, peer maps, clones
  or global registry. Reusing one `Menu` model as the context menu of several elements is not affected:
  the WinUI 3 native context menu builds a fresh flyout per open, and the custom presentation builds
  its own tree. `DropdownItem` has no native entry and may be shared by several `Dropdown`s. Assigning
  one `Menu` as several `MenuBarItem.submenu`s or installing one `MenuBar` into several Windows is a
  separate ownership problem outside this rule.
- WinUI 3 structural menu operations (`Items()`, the `MenuFlyoutItemBase` cast, `Append`, `IndexOf`,
  `RemoveAt`) fail fast with the operation name instead of being ignored; best-effort decoration
  (icons, accelerators, text) keeps its silent fallback.
- Each backend peer owns its callback-registry entries (WinUI3 `UiCallbackRegistryOwner`) and calls
  stored callbacks with the slot unborrowed (`invoke_slot`), as in §7b.
- The generic public properties of these types (`enabled`, `selected_index`, etc.) follow §5 unchanged.

## 9. Macro, constructor ABI and migration order

- Core controls use the existing class-backed `#[component] struct` + `#[component] impl` with a
  zero-argument `construct()`. Their constructor ABI `__elwindui_ctor_<Name>` is therefore exported by
  `elwindui-core`, together with `__elwindui_props_<Name>`. `abi_props` is no longer needed because the
  props macro and the ABI belong to the same declaring class.
- A generated component whose view root is a native builtin keeps its `into_any_view(self: Rc<Self>) ->
  elwindui::backend::AnyView`. Core-owned controls cannot name `AnyView`, so each backend exports a
  `#[doc(hidden)] trait __IntoAnyView` implemented for `Rc<T: NativeControlExt>`, and the generated method
  brings it into scope. Inherent `into_any_view` methods (unmigrated controls, generated components)
  still win method resolution.
- `elwindui::ui::Button` keeps resolving as a **Builtin** path in codegen (`dsl_type_origin`). Qualified
  paths, Cargo-renamed facades, same/cross-crate inheritance, required-input forwarding, multi-hop and
  rust-analyzer shadow keep using the PR #312 class-backed registry (`register_class_backed_constructor`).
  Only the declaring crate changes from backend to Core.
- Removal order (one stage per PR, every stage keeps the full gate green):
  1. Peer infrastructure + `NativeControl` + `Button` (WinUI3, GTK4 unsupported factory, testsupport mock
     factory, facade ctor from Core; AppKit sources updated here and verified later in #316, D5).
  2. `Window`.
  3. `CheckBox`, `RadioButton`, `Slider`, `ToggleSwitch`, `TextBox`, `TextArea`, `PasswordBox`.
  4. `Dropdown`(+`Item`), `Menu`/`MenuBar`/`MenuItem`/`MenuBarItem`, `ScrollView`, `TabView`(+`Item`).
  5. Remove `trait_only`/`struct_only`/`abi_props` (and `no_ancestor_forward`, which only applied to
     `struct_only`) from `#[component]` and `#[class]` parsing and expansion, together with the
     class-interface bridge and the skip entry point that served them. Using a removed mode is a compile
     error that names the mode and points to this design. The bridge fixtures, the cross-crate test
     (now `class_chain_cross_crate.rs`) and `testsupport.rs` become ordinary class chains, and negative
     trybuild cases cover every removed mode (`tests/ui/removed_class_modes.rs`). Done; a generic class
     in the middle of a chain, which only `struct_only` could express, is no longer supported.
- Compatibility: user code that only uses `elwindui::ui::*`, `view!`, `new!`, `#[component(inherits ..)]` and
  `#[overrides]` keeps compiling. User code that names a backend concrete type
  (`elwindui::backend::Button`) or that authored its own `trait_only`/`struct_only` classes breaks. That
  is accepted and recorded in the spec migration note.

## 10. Test strategy

- **Core unit tests with a mock factory** (counters per peer method):
  - one `create_*` per Component across mount/unmount/remount/show/hide/layout;
  - full push order (base `background`/`tooltip` → control props → callbacks) and values;
  - a rejected push (`false` then `true`) is retried on a later measure and then stops;
  - two-way echo suppression;
  - a single routed event per native activation;
  - Drop → `dispose()` once, `Weak` cannot upgrade, stale callback is a no-op with and without a
    user override;
  - a native callback whose handler releases the last owner finishes, then disposes once;
  - synchronous reentrancy from inside a peer call (§6 "Last write wins"): a stale background result does
    not hide a newer rejection, a reentrant text-style change converges without a `RefCell` panic, and
    the accessibility label/`disabled` follow the latest logical value;
  - `#[should_panic(expected = ..)]` for no factory, a different thread and an unsupported control;
  - a failed backend `init()` leaves no factory registered (backend test through an injectable bootstrap
    result).
- **Backend bookkeeping:** WinUI3 hosted test that toggling `is_default` 100+ times keeps the UI callback
  registry and the owner's registrations at baseline plus a constant.
- **Window:** a mock `WindowPeer` covers first-show retention, hide/re-show state, cancelled native close,
  reentrant close, accepted close release and popup teardown order.
- **Construction/inheritance regressions:** existing `class_backed_component.rs`, cross-crate fixtures,
  `new!`/`view!`/template, Cargo alias, multi-hop, generated→handwritten→generated, `#[overridable]`.
- **Removal:** trybuild compile-fail cases for each removed mode in `crates/elwindui/tests/ui/`.
- **Native hosts:** WinUI3 E2E on a Windows host, following `docs/agents/testing.md` host rules, is
  required for #313. AppKit compilation and macOS host E2E (including a click handler that releases its
  own Button) are #316 acceptance (D5). #313 records them as `DEFERRED → #316`, never as passed.

## 11. Alternatives rejected

- **Eager peer creation at construct:** requires a factory for every Core unit test and for any
  construction before `init()`, and keeps native resources for never-mounted controls.
- **Property-key mapper (`set_property(PropId, Value)`):** moves type errors to runtime and needs a
  dynamic value enum that duplicates the `#[prop]` schema.
- **Result-returning realization:** realization happens inside mount/measure, which has no error channel.
  Threading `Result` through those paths would change many signatures for a programming error.
- **Per-OS Core implementations behind `cfg`:** explicitly forbidden by #313. It would also reintroduce
  backend types into Core.
