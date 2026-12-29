# WinUI 3 backend design

Related specifications: [`../../specs/ui_spec.md`](../../specs/ui_spec.md), [`../../specs/graphics_spec.md`](../../specs/graphics_spec.md), and [`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md).

## Projection and startup

Docking's Windows floating host uses an OverlappedPresenter with a native resizing border
and hidden system caption. A retained native Grid reserves a 32px title area above the body;
its transparent Thumb moves AppWindow using a physical cursor-to-window offset, while the
centered 16px bold title TextBlock is not hit-testable. These events do not enter Core's
document drag coordinator. Drag callbacks weakly borrow a window-owned Rust Rc holding the
AppWindow handle; this avoids requiring native AppWindow weak-reference support. Theme
callbacks use native XAML weak references. The existing window callback registry owns event
registrations, and close clears the AppWindow holder and title-theme subscriptions.
The 32px logical inset is the single viewport/client-coordinate offset, and title width is
updated with the native viewport. Existing window close interception continues to own vetoes.

`build.rs` generates WinUI 3 / Win2D bindings and a separate `Windows.UI.Xaml.Interop` projection. Windows App SDK bootstrap and STA COM initialization occur on the UI thread before application startup.

Application hosting intentionally uses the small C++/WinRT `ApplicationT<App, IXamlMetadataProvider>` shim in `cpp/app_host.cpp`. The shim installs `XamlControlsResources` and calls one exported Rust startup callback. Window creation, controls, layout, rendering, events, and task execution remain in Rust.

This boundary is load-bearing: replacing the shim requires a separately approved design demonstrating correct WinRT composable-class behavior and `Application.Resources` initialization.

### Native artifact manufacturing

The native shim (`cpp/` → `elwindui_winui3_app_host.lib`, the accessibility component `Elwindui.WinUI3.Accessibility.winmd`, and the bootstrap `resources.pri`) is obtained in one of two build modes, selected only by the `ELWINDUI_WINUI3_BUILD_NATIVE` environment variable (Issue #294; a Cargo feature is deliberately not used because features unify across the dependency graph):

- **prebuilt** (unset or `0`, the default for every user and developer build): `build.rs` links `native/prebuilt/<TARGET>/elwindui_winui3_app_host.lib` and deploys that directory's `resources.pri` and accessibility WinMD to `target/<profile>/` and `target/<profile>/deps/`. No MIDL, C++/WinRT, MSVC compiler or makepri runs. A missing or unsupported target fails the build with an actionable message; there is no fallback to source compilation.
- **source** (`1`): the MIDL → `cppwinrt.exe` → `cc`/MSVC and makepri pipeline runs from `cpp/`. Any other value fails. With `ELWINDUI_WINUI3_PREBUILT_EXPORT_DIR`, the three outputs are copied to `<dir>/<TARGET>/`. That variable is rejected outside source mode, and no build ever writes the tracked `native/prebuilt/` tree. Before any work starts and before any directory is created, the destination is resolved (the canonical nearest existing ancestor, so symlinks and junctions are followed, plus the remaining components). It is rejected if it is the tracked tree, lies inside it, or contains it.

Prebuilt targets are exactly `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`, selected by Cargo's `TARGET` (never the host architecture). Per-target `.winmd`/`.pri` copies are intentional. The pure mode/target logic lives in `build_support.rs`. The `windows-bindgen` Rust projection, the Win2D / Windows App Runtime bootstrap DLL deployment and the `WindowsApp` link are common to both modes. **NuGet selection is pinned:** both modes read exactly Microsoft.WindowsAppSDK / Microsoft.WindowsAppSDK.WinUI / Microsoft.Graphics.Win2D at the versions in `build_nuget.rs`, which a test keeps equal to `tools/restore-winui3.ps1`. The Foundation, InteractiveExperiences and WebView2 versions are the ones those pinned `.nuspec` files declare. Other cached versions are never used, a missing pinned package fails the build, and the `WINDOWS_APP_SDK_WINMD` / `WIN2D_WINMD` / `WEBVIEW2_WINMD` overrides must be existing `.winmd` files whose resolved path (with `..`, symlinks and junctions resolved) lies inside a `<package>/<pinned version>/` directory. The build reads that resolved path. A pinned-looking segment that appears only lexically is rejected. This keeps the bindings, the C++/WinRT references and the deployed DLLs on the package set the prebuilt bundle was manufactured against. The build records its selection in `OUT_DIR/elwindui-winui3-nuget-packages.txt`. Prebuilt artifacts are release native builds consumed by both debug and release Rust builds; only C-compatible values cross the ABI. Building a final executable still needs the normal MSVC linker and Windows SDK import libraries; none are bundled.

**ABI generation anchor.** `cpp/app_host.cpp` exports `elwindui_winui3_native_abi_v4`, and `src/app.rs` calls it before `elwindui_winui3_run`, so a stale library fails at link time. Bump the suffix (C++, Rust, `NATIVE_ABI_VERSION` in `build_support.rs`) whenever an exported C function name/signature/calling convention, `ElwinduiAccessibilityNodeRecord`, `ElwinduiAccessibilityCallbacks`, or another native ABI assumption used by Rust call sites changes incompatibly. Internal changes that keep the boundary do not bump it. There is no runtime negotiation or dynamic loading.

**Ownership and provenance.** `native/prebuilt/` is a tracked binary release payload owned by `.github/workflows/winui3-prebuilt.yml`: native `windows-2025-vs2026` (x64) and `windows-11-vs2026-arm` (ARM64) runners each build their own target from source (`tools/build-winui3-prebuilt.ps1`), one job assembles and verifies both (`tools/assemble-winui3-prebuilt.ps1`, `tools/verify-winui3-prebuilt.ps1`), both runners final-link `custom-controls-demo` against the candidate in prebuilt mode, and only then is `winui3-prebuilt-verified` uploaded. The workflow is read-only; a maintainer promotes a reviewed artifact with `tools/promote-winui3-prebuilt.ps1`, which replaces the tracked tree transactionally. `native/prebuilt/manifest.json` (schema 1) records the source commit, `source_inputs_sha256` (a digest of the native generation inputs listed in `tools/winui3-prebuilt-common.ps1`), the pinned Windows App SDK/WinUI/Win2D versions, the native ABI generation, the CI run, and per-target runner label, Windows SDK/MSVC/Rust versions and artifact SHA-256. The verifier treats a digest mismatch with the current checkout as a stale bundle; `build.rs` does not parse the manifest.

`crate::app`'s `WINDOWS` and `TRAYS` registries (Issues #254, #401) are the application-layer strong lifetime authorities for shown `Window` (`Rc<dyn WindowExt>`) and `TrayIcon` (`Rc<dyn TrayIconExt>`) owners. During `startup_trampoline()` (before user `startup()` runs), the backend configures `Application::Current().SetDispatcherShutdownMode(DispatcherShutdownMode::OnExplicitShutdown)` (Issue #413) so closing a transient `Window` or an independent `InnerTrayPopupSurface` `XamlWindow` never triggers WinUI 3's default `OnLastWindowClose` shutdown while a `TrayIcon` remains retained; application exit is unified in `crate::app::exit_if_idle()` (`WINDOWS.is_empty() && TRAYS.is_empty()`) and explicit `elwindui::application::exit()`, both terminating via `Application::Current().Exit()`. See `docs/design/runtime/component_lifecycle_design.md` §4j and `docs/design/runtime/tray_icon_design.md` §4 for the full cross-backend invariants and rationale.

## Native hosting and layout

Tree hosts own XAML roots, ElwindUI owner mappings, viewport layout, activation, and native child reconciliation. WinUI widgets remain leaves selected by the common NativeControl design.

`TreeHost` is a viewport *consumer*, never its own viewport producer (Issue #261 review remediation): it stores one explicit `TreeHostViewport` (`Some(width)`/`Some(height)` constrained, `None` unconstrained), set exclusively by its owner through `TreeHost::set_viewport`, and `relayout_static_pass` measures/arranges against that stored value alone — never against `Canvas.Width`/`Height`/`ActualWidth`/`ActualHeight`, and `TreeHost` does not observe its own `Canvas.SizeChanged`. A host self-observing the native size its own layout just produced is a same-host feedback cascade, not a legitimate relayout trigger — confirmed directly: routing `Canvas.SizeChanged` back into the same host's own scheduling produced 595+ queued relayout cycles and 112.5s+ of cumulative text-measurement time on one host during live `docking-demo` testing before this was fixed.

Each backend host boundary has exactly one declared viewport authority that calls `set_viewport`:

- the top-level `Window` — `Window.Bounds` (synchronous, at construction/`set_content`/right after `Activate()`) and `Window.SizeChanged` (ongoing, registered once in `InnerWindow::new`) push a constrained width and constrained content height (with a `MENU_BAR_HEIGHT` inset when `set_menu_bar` is used) — the same authority a floating `Docking` window uses, with no Docking-specific sizing path;
- a `TabView` page host — `InnerTabView::resize_content_host`, driven by the native `TabView`'s own content viewport (the native `TabView` is page switching only, Issue #334: `IsAddTabButtonVisible`, every item's `IsClosable`, `CanDragTabs` and `CanReorderTabs` are false and no add/close events are registered; the #304 hidden accelerator placement stays); only the selected page's host is laid out, and an unselected page's host stores its viewport without laying out (`set_viewport`'s inactive/suppressed short-circuit);
- a `ScrollView` content host — `sync_scroll_view_cross_axis`, driven by the native `ScrollViewer`'s own viewport; the non-scrolling axis is constrained, the scrolling axis is `None` (unconstrained), and the resulting natural-size growth on that axis is presentation output only, never fed back as a new viewport;
- a `Popup` host — `PopupRequest.size`, pushed once before the popup's content tree is attached.

Any future native control that owns a nested `TreeHost` must declare its own viewport authority the same way and update its child only through `set_viewport` — never through a native size-change notification on that same child.

`Window.backdrop` (and legacy `Window.transparent`, resolved by Core to an effective `SurfaceBackdrop`) and popup surfaces share `inner::backdrop` (Issue #405). For `XamlWindow`-backed hosts (`InnerWindow` and `InnerTrayPopupSurface`), `System`/`Glass`/`Translucent` configure `Window.SystemBackdrop` using `MicaBackdrop` (`Window` `System`) or `DesktopAcrylicBackdrop` (`Popup` `System`, and explicit `Glass`/`Translucent`) with transparent root `Canvas` backgrounds so the system material shows through, falling back safely if an OS/WinRT call fails; `Solid` clears `SystemBackdrop` and restores the default `Canvas` background; `Transparent` clears `SystemBackdrop` and sets an alpha-0 `SolidColorBrush` on the root `Canvas` without changing decorations or the host's input surface. XAML `Popup`-backed `InnerPopupSurface` has no `Window.SystemBackdrop`, so it maps `System`/`Glass`/`Translucent`, `Solid`, and `Transparent` onto its `TreeHost` root `Canvas` background with appearance-adaptive translucent/opaque brushes, observes live platform appearance changes while open (skipping `Transparent` and releasing the subscription on close), and falls back safely. `Window.always_on_top` is retained by `InnerWindow` and applied to the `AppWindow`'s `OverlappedPresenter`; `show()` reapplies it so a pre-activation setter is not lost while the native presenter is being established.

Arrange writes explicit `Width` / `Height` for Canvas positioning. Before every natural `Measure`, the adapter resets both values to `NaN` (`Auto`), invalidates native measure, and then measures with the current constraint. This prevents arrange-time sizes from becoming a self-reinforcing natural-size cache.

NativeControl natural measurement has a two-stage first-show lifecycle. The initial Core/render pass
is bootstrap-only: a newly projected FrameworkElement that is not yet `IsLoaded` contributes
provisional zero natural size while the replay appends it to the real XAML Canvas. Each replay batch
of genuinely new native controls then owns one explicit Loaded barrier. When the barrier completes,
one or more controls having reached Loaded causes one root Measure invalidation and interactive
RelayoutHost flush; all-cancelled batches cause no readiness relayout. A one-control batch and a
many-control batch therefore have the same one-relayout readiness cost, while retained controls and
render-only TextBlock projections receive no new Loaded wiring. Native child teardown removes the
Loaded token and cancels unresolved participation, so tree replacement cannot strand a batch.

The barrier holds only a weak Core root and resolves through the existing per-host pending/ticket
and `RelayoutCycleState` machinery. Queued, interactive, and dispatcher-fallback realizations report
whether an actual coalesced pass ran; a successful geometry-affecting pass refreshes the Core-owned
accessibility snapshot once. The synchronous force path keeps its existing single post-pass rebuild.
This publication follows realized geometry rather than individual Loaded notifications and adds no
Canvas-size feedback or recurring layout trigger.

For bounded first-layout verification, `ELWINDUI_WINUI3_DIAGNOSTICS` reports the host id and member
count for each new-native batch, its completion, the relayout source/kind and realization result,
and changed NativeControl projection rectangles. These records are diagnostic observability only;
they do not add a public API or a recurring layout trigger.

The root Canvas forwards self-drawn pointer press/move/release/canceled events to the common `PointerDispatcher`. Every `TreeHost` permanently owns one transparent, hit-test-visible `Rectangle` at `Canvas.Children()[0]`; it spans the final relayout extent, including an unconstrained axis's natural arranged size, and is never part of dynamic reconciliation. Render-only XAML projections remain input-transparent, so blank/self-drawn hit testing resolves to this surface and bubbles to the root Canvas. For a new or uncaptured pointer stream, the source boundary is exact identity: only the root Canvas or that host's exact input surface is forwarded to Core; native XAML children and unrelated descendants remain native-owned. After a self-drawn press has been accepted and native capture succeeds, that captured pointer ID remains Core-owned through move and release, including when a later routed event reports a native XAML child as `OriginalSource`, until release, cancellation, capture loss, or host teardown clears the existing capture lifecycle. An unrelated pointer ID remains native-owned. A successful release relinquishes the native pointer. `PointerCanceled` clears and notifies the Core capture before the Canvas releases its native captures; the resulting `PointerCaptureLost`, or an independently initiated capture loss, enters the same idempotent Core cancellation path. A weak `WinUI3PointerGestureHost` applies the Core-first ordering for subtree unmount, host deactivation, and tree replacement/clear.

Private E2E observability is gated by `ELWINDUI_WINUI3_POINTER_TRACE_PATH`. When set, the native
root-Canvas bridge appends and flushes JSONL records containing event, pointer id, source
classification, Core forwarding, root/screen positions, monotonic order, capture success, and the
actual success/failure of native capture release recorded after the release call. The trace never
emits a fabricated `CoreCancellation` callback marker; exactly-once Core cancellation is proved by
combining forwarded native cancellation events with the application Probe canceled count. Trace
failures are ignored by production behavior and never alter `Handled`. When the trace path and
`ELWINDUI_WINUI3_E2E_RELEASE_CAPTURE_ON_PRESS=1` are both present, a Core-accepted press whose
`CapturePointer` succeeds immediately releases that same native pointer and records the actual
release result. The hook performs no Core cancellation; the resulting native `PointerCaptureLost`
travels through the existing callback. Both mechanisms are absent by default and are not exposed
through public APIs or DSL properties.

Real `NativeControl` children remain native input owners and therefore remain hit-testable. Host activation gates the root Canvas: deactivation performs the existing cancellation/native-capture release first, then disables root hit testing while retaining the permanent surface; reactivation restores root hit testing before the existing relayout. The surface's identity, fill, position, size path, and own hit-testability are independent of `Window.transparent`. `WinUI3CoordinateHost` weakly references the Canvas and promotes the existing `ContentCoordinateConverter`/rasterization-scale path for both root-to-screen and screen-to-root conversion, including transforms between Canvas and XamlRoot content.

## Rendering

Win2D handles retained primitive replay for paths, images, gradients, brushes, clipping, opacity, strokes, and supported blend operations. Composition resources and image caches are owned by the render group or host that created them and are released on removal/deactivation.

Native XAML children and Win2D/Composition islands are reconciled from the same active visual tree. A non-selected hosted subtree keeps UI/native control state but releases render resources.

The render tree is flattened with Core's coordinate rule, the same one `engine.rs` hit testing uses: a group's local-to-root transform is its parent's, then its layout offset, then its local presentation transform. Commands, group clips and Composition nodes are expressed in group-local coordinates with that transform. A projected `Text`/`NativeControl` child is placed at its transformed top-left corner (`Canvas.Left/Top`) with only the linear part as its `RenderTransform`, so a pure translation places it exactly as an untransformed child. A group's `clip_to_bounds` clip brackets the group's own commands and all of its descendants ([#350](https://github.com/puchinya/elwindui/issues/350)). Composition nodes are clipped exactly through the island clip stack, together with command-level clips. A projected child cannot join a clipped island, so it is clipped by XAML `UIElement.Clip` (a `RectangleGeometry`, which clips XAML hit testing as well as rendering) to the axis-aligned intersection of the active clips (a rounded, path or rotated clip contributes its bounding box; a clip with no area is empty however it is transformed), mapped into the element's local space. A fully clipped child gets an empty clip, loses hit testing and tab stop, and hands any XAML or Core keyboard focus to the host Canvas. It is never collapsed or detached: native measurement uses XAML `Measure()`, which a collapsed element answers with zero, and Canvas child structure stays owned by `set_tree`.

A native control that is not rendered in a relayout pass because it or an ancestor is collapsed (for example on an unselected `CustomTabView` page) is treated like a collapsed control in WinUI itself: while its Core owner is still in the hosted tree, the same XAML element stays attached, hidden in place the same way as a fully clipped one (empty clip, no hit testing or tab stop, focus handed to the host), and returns in place when it is rendered again. It is not detached or recreated, so its native state survives. Only a control whose owner left the tree is detached; deactivating the host or replacing its tree still detaches everything. A Core focus request to a collapsed owner is refused before any XAML focus is attempted ([#350](https://github.com/puchinya/elwindui/issues/350)).

An island's clip geometry is built in host coordinates and translated by the island origin. When an island moves while its clip specs stay equal, the cached clip is re-anchored to the new origin rather than keeping the old translation ([#350](https://github.com/puchinya/elwindui/issues/350)).

When a Composition node recreates its visual (for example, a vector image whose
destination changes), the island reconnects its child visuals even if stable node
IDs and their order are unchanged. The attached visual must match the retained
node's current resource after a move or resize.

## Theme and text

Opt-in `ELWINDUI_PERF_TRACE` startup milestones record Unix milliseconds for bootstrap entry,
application callback entry, completed window activation/layout, and the first XAML rendering
callback with realized content. The first-frame probe reuses the host-owned Rendering registration,
is armed only for diagnostics, and disarms after reporting; teardown revokes it as usual. These
milestones distinguish application startup from driver discovery overhead, and rendering callback
readiness from a screenshot that confirms displayed pixels.
`ELWINDUI_STARTUP_TRACE` enables just these milestones without verbose per-property performance
logging. Acceptance timing uses this mode with no concurrent build/check/test workload.

Brush and text adapters set or clear dependency properties. Native appearance (`theme_environment_spec.md` §6a) lives in `src/appearance.rs`: `init()` subscribes once to the application environment's `appearance` through `elwindui_core::theme::observe_application_appearance`, and the subscription is dropped when the last window is released. Theme roots are each window's root content (re-registered whenever the window replaces its content for a menu bar or a floating title bar) and each windowed `Popup` child, because a `Popup` outside the visual tree does not inherit its owner's theme. A root gets the current `ElementTheme` (`System` → `Default`) at registration and on every change. An outer apply pass stops as soon as a nested change, raised from `ActualThemeChanged`, has superseded it; only `RequestedTheme` is written, never tree structure. Menu flyouts and tooltips forward their placement target's theme themselves. The roots are held weakly and the list is copied before applying, so an `ActualThemeChanged` handler may register another root. The same module registers the `platform_prefers_dark()` provider (forced value, or the OS app mode from the `UISettings` background under `System`) and notifies self-drawn chrome after every apply. At the first root registration it subscribes to `UISettings::ColorValuesChanged`; that event is raised on a worker thread, so the handler only enqueues onto the UI thread's `DispatcherQueue`, where `notify_platform_appearance_changed()` runs. The token is revoked at teardown. `WinUi3TextBackend::default_text_style` uses the Fluent `TextFillColorPrimary` of the effective appearance (`#E4000000` / `#FFFFFFFF`) when it is known, because the out-of-tree scratch `TextBlock` keeps the theme the application started with.

Text measurement uses a scratch XAML `TextBlock` with the same conversions used by rendered text. `PlatformDefault` uses ClearValue-equivalent behavior.

Windows environment setup and troubleshooting commands belong in [`../../agents/winui3.md`](../../agents/winui3.md); support and verification belong in [`../../status/backend_status.md`](../../status/backend_status.md).

## Animation projection

`CompositionTarget.Rendering` is the frame source only. The Core presentation
transform (uniform scale, rotation, translation, and origin) and effective
opacity are projected to native XAML children, preserving the common/native
input boundary. Exiting children suppress pointer, focus, and default
activation while remaining visible until Core completes the transition.

The Rendering event token is revoked when the runtime becomes idle and during
host teardown. Projection failure follows the Core safe-cleanup path and cannot
retain an interactive outgoing native child.

## Accessibility projection

WinUI accessibility is a projection of the Core semantic snapshot, not a read of
native child control state. The actual `TreeHost` backing element is a
Canvas-compatible C++/WinRT XAML subclass whose `OnCreateAutomationPeer` returns
the custom root peer. `GetChildrenCore` and virtual child peers read Core values
through the narrow Rust C ABI; peers are cached by integer `AccessibilityId`.

C++ owns only composable host subclassing, AutomationPeer mechanics, copied-value
translation, and callback-context lifetime. Rust/Core owns roles, traversal,
state, IDs, action dispatch, and user callbacks. The bridge detaches before host
destruction and returns empty/unavailable data for late calls. Native XAML
projection children use the narrowest accessibility-view suppression needed to
avoid public duplicates. A raw HWND-wide `WM_GETOBJECT` provider is not used.

The root peer exposes Core name, control type, root-relative-to-screen bounds,
enabled state, keyboard focus, semantic children, and focus. Invoke, Toggle,
RangeValue, Value, SelectionItem, and ExpandCollapse patterns are advertised only
when the Core node advertises an executable matching action.

The snapshot is rebuilt after a successfully realized geometry-affecting queued or interactive
relayout, including the immediate fallback used when dispatcher enqueue is unavailable or rejected.
Loaded notifications are barrier inputs, not accessibility publication triggers; one reconciliation
batch therefore produces at most one post-layout snapshot refresh. Synchronous TreeHost force paths
retain their existing single post-pass rebuild so the same geometry change is never published twice.
