# AppKit backend design

Related specifications: [`../../specs/ui_spec.md`](../../specs/ui_spec.md), [`../../specs/graphics_spec.md`](../../specs/graphics_spec.md), and [`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md).

## Layering

The backend follows `native_ui -> inner -> host -> render -> ffi`.

- `native_ui` translates public control properties and events;
- `inner` owns Objective-C target/delegate objects and low-level view behavior;
- `host` owns root trees, viewport, layout scheduling, activation, and owner mapping;
- `render` replays retained groups through Core Graphics and Core Animation;
- `ffi` contains narrow Objective-C/runtime calls not provided by safe wrappers.

Native AppKit types never cross the common `elwindui-core` API.

## Application and host

Application startup runs on the main thread. Window and tree hosts own AppKit views and schedule coalesced layout/render passes on that thread. An independently hosted subtree, such as TabView content, has its own `TreeHost` and activation state.

`Window.backdrop` (and legacy `Window.transparent`, resolved by Core to an effective `SurfaceBackdrop`) and `PopupSurface` (`InnerPopupSurface` for both `Window`-owned borderless `NSWindow` and `TrayIcon`-owned `ElwinduiTrayPopupPanel`) share `inner::backdrop` (Issue #405). On macOS 26+, `System` and `Glass` resolve `NSGlassEffectView` dynamically at runtime (`AnyClass::get(c"NSGlassEffectView")` gated by OS major version `>= 26`, avoiding hard link dependencies) and host `TreeHost` as its `contentView` with `NSWindow.opaque = false` and `NSColor::clearColor()`. On older macOS or for `Translucent`, the backdrop falls back to `NSVisualEffectView` (`UnderWindowBackground` + `FollowsWindowActiveState` for `Window`; `Popover` + `Active` for `Popup`) with `BehindWindow` blending. Borderless popups apply a `12.0pt` continuous corner radius (`kCACornerCurveContinuous` + `masksToBounds = true` on `NSGlassEffectView`, `NSVisualEffectView`, and `SolidPopupContainerView`, plus `NSGlassEffectView.cornerRadius = 12.0`, so both the effect and WindowServer's key-panel shadow rim follow the rounded corners without a square outline, Issue #410) and shadow for `Glass`/`Translucent`/`Solid` (`Solid` via an appearance-aware `SolidPopupContainerView` with `NSWindow` clear background so corners remain rounded), and clear background with `hasShadow = false` for `Transparent`. Dynamic `set_backdrop` transitions use a window-scoped reparenting guard so all `TreeHost`s (top-level and nested inside `TabView`/`ScrollView`) in that window skip spurious same-window detach cancellations and focus loss, unwrap/restore AppKit field editors and `firstResponder` when focus was inside `TreeHost`, keep frames synchronized, and call `invalidateShadow()`. `Window.always_on_top` switches the same native window between `NSFloatingWindowLevel` and `NSNormalWindowLevel`, so both backdrop and window level can change before or after display without recreating the host tree.

Native appearance (`theme_environment_spec.md` §6a): `init()` subscribes to the application environment's `appearance` and sets `NSApp.appearance` (`nil` for `System`, Aqua, DarkAqua). The subscription lives for the main thread's lifetime. Windows, popups and menus inherit the application appearance natively. After each apply, and on `AppleInterfaceThemeChangedNotification` (observed for the process on the main operation queue), it calls `notify_platform_appearance_changed()` so self-drawn chrome re-selects its palette (Issue #370). Self-drawn text with no `foreground` follows the same appearance per host (Issue #384): each replay pass resolves `NSColor::labelColor()` to concrete sRGB under the `TreeHost`'s own `effectiveAppearance` and bakes it into the `CATextLayer` string. The resolved color is part of `GroupCacheKey`, so a change rebuilds every group once and an unchanged one keeps cache hits. `viewDidChangeEffectiveAppearance` (sent for an OS change and for a forced `NSApp.appearance`) only requests a paint-only pass; inside `relayout()` it defers through `needs_another_pass` like a reentrant `request_relayout`, and a root with no retained render tree is always measured first, so a pending paint-only request cannot skip a new root's first `Measure`. The dynamic color is not left in the layer because the time `CATextLayer` resolves it is not under our control.

Owner mapping associates native views and event targets with weak ElwindUI owners. Disposal removes delegates, notifications, and mappings before releasing the view.

`crate::app`'s `WINDOWS` registry (Issue #254) is the application-layer strong lifetime authority for the final most-derived `Rc<dyn WindowExt>` once a `Window` has been shown for the first time — retained via `retain_window` on first `show()` (keyed off `__self_weak`, captured at `Window::construct()`), with the retention id stored on `ElwinduiWindowIvars`. Release happens from a new `ElwinduiWindow::windowWillClose:` delegate method, deliberately distinct from the pre-close veto hook (`windowShouldClose:`, below) — `windowWillClose:` holds a temporary strong native retain across the release call so releasing the Rust owner cannot free `InnerWindow`'s `Retained<NSWindow>` while AppKit is still inside the native close callback. Application termination remains `applicationShouldTerminateAfterLastWindowClosed:`, unaffected by this registry. See `docs/design/runtime/component_lifecycle_design.md` §4j for the full cross-backend invariant and rationale.

`TreeHost` forwards self-drawn mouse press/move/release through the common `PointerDispatcher`; AppKit's drag event overrides preserve delivery during an active press. A self-drawn press also makes the host the window's first responder so Escape reaches the same host during the gesture. Escape, key-window/application deactivation, host suppression, view detachment/window transfer, and hosted-tree replacement/clear cancel the Core gesture before teardown. A weak `AppKitPointerGestureHost` lets common subtree unmount perform the same ordered cancellation without retaining the native view.

A weak `AppKitCoordinateHost` converts between flipped view-root coordinates and Core's top-left/Y-down logical desktop coordinates using `NSWindow` point conversion and the primary-screen-height flip. Context requests and ordinary pointer payloads share this conversion.

## Layout and native controls

Common layout measures native controls through AppKit fitting/intrinsic size and applies arranged rectangles in host coordinates. Scroll content is wrapped by the native scroll view plus an ElwindUI content root; the public content tree remains backend-neutral.

Native control properties are synchronized from local, text-style, and Theme revisions. Clearing a Theme-backed property restores system font, label color, appearance, or other AppKit default instead of assigning a common hard-coded value.

`NSSecureTextField` uses the system secure-entry font cascade. Ordinary text-style synthesis is not applied when it can break secure mask glyphs.

AppKit `TabView` is a standard `NSTabView` with the embedded top-tab bezel appearance (Issue #334, replacing the custom chip strip adopted by #167). Native TabView is page switching only, so the add/close affordances that motivated the custom strip no longer exist; documents use `CustomTabView`. `NSWindow` window tabs and drawn imitations are not used, and tab appearance, truncation and overflow are AppKit's.

- **Content area.** `NSTabView` removes an unselected item's `view` from the window, which would detach and reattach a page `TreeHost` on every switch. Each `NSTabViewItem` therefore carries an empty placeholder view, and a content container is laid over the `NSTabView` as a sibling inside a root view. The root's `layout`/`resizeSubviewsWithOldSize:` keep the container's frame equal to `NSTabView.contentRect`, the size authority for the pages. Every page keeps its persistent `TreeHost` in that container. Only the selected host is unhidden and active; the others stay hidden and suppressed. `measure` is `NSTabView.minimumSize`.
- **Selection.** `NSTabView` selects on its own when an item is inserted into an empty control, when the selected item is removed, and on reinsertion, and its delegate callbacks fire synchronously. While the peer makes a structural change (insert, remove, reorder via remove+insert, since there is no move) or a programmatic selection, `tabView:shouldSelectTabViewItem:` vetoes every selection except the one item the peer permits. Core's selection is therefore the only one shown, and `didSelect` reports only user selections (show the page, then notify). `selectTabViewItem(nil)` is ignored. An empty or out-of-range index is shown as no selection by reinserting the selected item with selection vetoed, so the native control is left with nothing selected.
- **Lifetime.** The delegate holds only a `Weak` to the peer state and is owned by the peer, because `NSTabView.delegate` does not retain it. `dispose` and drop detach the delegate and the user-selection callback.
- The AppKit `unmount_content` is still a no-op (unchanged since #313); replacing the strip did not add hosted-content retirement.

## Rendering and cache lifetime

Render groups replay into Core Graphics/layers with balanced clip, transform, and opacity state. Layer/image resources are owned by the corresponding render node and pruned when reconciliation removes or deactivates it. A group outside its inherited `clip_to_bounds` clip is hidden, and one across the clip's edge gets a rectangular layer mask at that edge; clips that do not overlap combine to an empty clip. Under a presentation transform a crossing group is only culled by bounding box, because clips are kept in layout space.

Memory measurement reports are Issue evidence, not durable architecture. Durable cache ownership decisions belong here; current measured results belong in backend status.

## Animation projection

The host's existing native-island container is the transform and input boundary
for a `NativeControl`. Core supplies presentation transform and effective
opacity; AppKit applies them to the island without changing the common
animation model or permanently layer-backing every native control. Paint/native
Z-order reconciliation remains the existing traversal order.

During exit, the island remains visible for rendering but suppresses pointer,
default-action, accessibility, and focus participation. Suppression is
synchronous; if the native suppression operation fails, the host removes the
island immediately rather than leaving an interactive outgoing control.

A native control that is not live in a replay pass (not rendered: for example it or an ancestor is collapsed, such as an unselected `CustomTabView` page) is not left at its previous frame. While its Core owner is still in the hosted tree its island stays attached and is hidden in place (`setHidden`, first responder moved to the host first), keeping its native state like a hidden `NSView`, and is shown again when rendered; an island whose owner left the tree is detached immediately ([#350](https://github.com/puchinya/elwindui/issues/350)). Native islands always stack above paint: when paint containers are reordered, each island is re-added and its backing layer is moved back to the top of the host layer, because `addSubview:` of an existing subview does not reorder that layer (Issue #334).

Each native island is a stable backend-owned `NativeIslandView` object for the
whole Active -> Exiting -> removed lifetime. It remains the transform/input/native
containment boundary, but it is not a public semantic child of `TreeHost`.
`TreeHost` exposes cached synthetic `NSAccessibilityElement` objects keyed by
Core `AccessibilityId`; their children, order, role/name/value/state, bounds,
focus, hit testing, and actions come only from the Core snapshot. The island
returns no public accessibility children in both Active and Exiting states, so
raw inner native controls cannot duplicate Core semantics. AX focus follows the
same rule: while a native view (or its field editor) inside an island is first
responder, `ElwinduiWindow.accessibilityFocusedUIElement`, and so the application's,
reports the owner's synthetic element, or the host when the owner has no current
node, never the hidden native view
([#387](https://github.com/puchinya/elwindui/issues/387)). Exiting still
synchronously suppresses accessibility and hit testing while retaining visual
transition geometry. Cache pruning and advisory notifications follow effective
snapshot changes, and cache/callback teardown happens before native host release.

CVDisplayLink is only a frame source. Its callback schedules a main-thread host
tick and never mutates Core UI state off the main thread. The link is stopped
and released when the per-host runtime becomes idle or the host tears down.
