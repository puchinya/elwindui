# Input and focus design

Related specification: [`../../specs/ui_spec.md`](../../specs/ui_spec.md).

## Input routing

Backends normalize pointer and keyboard messages into backend-neutral event arguments. Hit testing starts at arranged, visible, active roots and walks visual children in reverse paint order. NativeControl messages first resolve their ElwindUI owner.

Each self-drawn host owns one `PointerDispatcher`. Native pressed/moved/released/canceled events carry both a root-relative point and an optional normalized screen point into that dispatcher. The dispatcher performs implicit capture: after a press, moved/released route to the pressed element until every held button is released, while hover transitions continue to use the current hit test.

Cancellation atomically takes the active press state and clears pending tap/double-tap recognition before bubbling `on_pointer_canceled` to the captured target. The payload uses the last observed root/screen position and modifiers with `button = None`. Taking state first makes cancellation idempotent and safe when a handler re-enters cancellation. The next move uses a fresh hit test.

`PointerGestureHost` is installed on the hosted root alongside the other host capabilities and holds only weak backend links. `unmount_subtree` consults it before lifecycle teardown; a matching captured subtree is canceled and the backend releases native capture before any element unmounts. Tree replacement, host clearing, and host deactivation use the same ordering.

AppKit forwards its `NSView` mouse overrides directly and cancels on Escape, window/application deactivation, host detachment, and tree replacement/clear. WinUI3 listens on the root `Canvas`, where a permanent transparent host-owned input surface supplies the native hit-test source for blank/self-drawn content. For an uncaptured stream, its `OriginalSource` classifier admits only the exact root Canvas or that exact surface; a native XAML child and unrelated XAML descendants remain native-owned. Once a self-drawn press has been accepted and native capture succeeds, the same captured pointer ID remains Core-owned through move/release and continues through a later native-child `OriginalSource` until release, cancellation, capture loss, or teardown. An unrelated pointer ID routed from a native child remains native-owned. Native pointer capture keeps move/release delivery working outside the Canvas, and `PointerCanceled`/`PointerCaptureLost` enter the common cancellation path before native capture is released. Host deactivation cancels/releases first, then gates the root Canvas's hit testing; reactivation restores it before relayout. The surface remains attached and hit-testable independently of `Window.transparent`.

Wheel deltas reach Core in logical pixels: AppKit passes precise scrolling deltas through and scales line deltas by 16, WinUI3 scales a 120-unit notch to 48. `PointerDispatcher::handle` returns whether a wheel handler set `handled`. Both backends let the tree go first and pass the event on to the enclosing native scroll view only when it was not handled (AppKit by calling `super`, WinUI3 by leaving `Handled` unset), so one wheel step never scrolls two levels.

`CoordinateHost` is installed on the hosted root parallel to `RelayoutHost` and `FocusHost`. Descendants discover it by walking the Visual-parent chain. The host owns all platform conversion: Core and custom controls only see top-left/Y-down logical desktop coordinates and receive `None` on conversion failure. The same promoted backend conversion is shared with Context Menu placement; Window position/titlebar estimation is forbidden.

Routed events use one precomputed route so tree mutation during a handler does not change the current dispatch. Tunnel travels root-to-target, direct dispatches only to the target, and bubble travels target-to-root. `handled` prevents later ordinary handlers while explicitly opt-in handled-event observers may still run.

## Focus

One focus tracker per host owns the focused element and its acquisition-mode `FocusState`. Focus
changes validate that the target is active, focusable, and attached; they dispatch loss before gain
and synchronize the native widget where one exists. Backends do not create a second focus owner.

WinUI3 native acquisition mode comes from the synchronous `GettingFocusEventArgs.FocusState`
notification. `GettingFocus` records only transient event metadata; it does not commit Core focus
because the movement can still be canceled or redirected. `GotFocus` confirms the movement,
consumes that metadata, resolves the same Core owner, and dispatches the native focus transition.
If the correlation is missing, the backend may use the later native property only as a diagnostic
compatibility fallback; the post-hoc `UIElement.FocusState` value is not required to equal a Core
programmatic request.

Native focus callbacks resolve back to the same owner mapping. Re-entrant callbacks caused by
programmatic native focus must converge on the already selected owner rather than producing a
second transition. Same-target requests remain idempotent and do not rewrite the acquisition mode
or dispatch another loss/gain pair.

AppKit can move first responder to the window itself and straight back to the same native leaf
within one event (a text field ending and re-beginning editing on Return). A focus-out to the window
(rather than to another view) is therefore reported on the next main-queue turn and dropped if the
same owner holds first responder again by then; focus-outs to another view stay synchronous.

On AppKit, a Core focus request for a native control also makes its native view first responder
(a self-drawn target takes first responder back to its host), and the bridge reports that gain as
`Programmatic`. Tab and Shift+Tab traversal handled by a host does the same for the element it
focused: Core moves focus first (`Keyboard`), then the first responder follows, and the bridge's
re-entry is a same-target no-op ([#383](https://github.com/puchinya/elwindui/issues/383)). Tab and
Shift+Tab typed while a native text control (`TextBox`, `PasswordBox`, `TextArea`) is first
responder arrive as the editor's `insertTab:`/`insertBacktab:` command instead of a key event. The
control's delegate hands them to the nearest enclosing host, which runs the same path as a Tab on
the host (`on_key_down` first, `move_focus` if unhandled, then the first responder follows). AppKit's
own key-view loop and tab insertion do not run
([#381](https://github.com/puchinya/elwindui/issues/381)). A native control that does not consume a navigation key in `keyDown:` (an
`NSSlider` with an arrow) lets it bubble to the host: Core still sees it, and then arrows,
Home/End and Page Up/Down go straight to the window, which turns them into the control's command
(`moveRight:` and so on); they skip any ancestor host, whose Core focus must not see them again. Tab stays with Core's focus navigation and Return with
the default-button forwarding, so neither is handled twice.

## Keyboard navigation

Tab order is derived from active visual traversal plus `is_tab_stop` and explicit ordering metadata. Collapsed or inactive subtrees are excluded. An element with the doc-hidden `skips_descendant_tab_stops` keeps its own place and leaves out its descendants (WinUI `TabNavigation="Once"`; used by `CustomListView`). While such a descendant has focus, `Tab` continues from the element and `Shift+Tab` goes to it. Directional and shortcut dispatch share the same participation predicate, and so does focus itself: `FocusTracker::set_focus` (and so every programmatic, accessibility or native focus request) refuses a target that is collapsed or under a collapsed ancestor, the way WinUI `Control.Focus` does, and a focused element that later becomes collapsed is released before the next key or text input is dispatched, so input never reaches a hidden element and `Tab` restarts from the reachable order ([#350](https://github.com/puchinya/elwindui/issues/350)). Clipping is presentation only and does not change focus eligibility.

Shortcut registration belongs to the mounted host. Unmounting or deactivating a subtree makes its shortcuts unavailable without destroying component state. A shortcut raises its event with no payload (`ShortcutRegistry::try_dispatch` dispatches `()`), like WinUI `KeyboardAccelerator` invoking a Click rather than a Tapped. Codegen therefore rejects `#[shortcut]` on an event that carries a payload (a declared `fn(T)`, a common typed `UIElement` event such as `on_tapped`, or a handler closure with a parameter) with a compile error, instead of letting the first key press hit the routed-handler payload-type check ([#362](https://github.com/puchinya/elwindui/issues/362)).

## Accessibility

The Core-owned semantic accessibility runtime is specified in
[`accessibility_design.md`](accessibility_design.md) and
[`../../specs/accessibility_spec.md`](../../specs/accessibility_spec.md). Accessibility focus uses
the same per-host Core focus tracker described above; it does not create a second focus owner.
Semantic traversal is independent from native widget hierarchies and excludes collapsed,
inactive, exiting, and accessibility-hidden subtrees immediately. Backend-only helper views remain
hidden unless Core exposes them as an independently meaningful semantic element.
