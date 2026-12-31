# Control implementation status

Snapshot: 2026-09-06. Public behavior is defined by [`../specs/ui_spec.md`](../specs/ui_spec.md).

## Current support matrix

| Control | AppKit | WinUI 3 | GTK4 | Current state |
|---|---|---|---|---|
| Window | ✅ | ✅ | ⬜ | Lifecycle, transparent client surface, and normal/topmost ordering are implemented. |
| TrayIcon | ✅ | 🚧 | ⬜ | Core-owned top-level host component (`inherits TrayIcon`) with `IconSource` icons, declarative `menu` (`Native`/`Custom`) and `popup: view! { .. }` (solo or combined), and tray-aware termination / `application::exit()` ([#401](https://github.com/puchinya/elwindui/issues/401)). AppKit implemented and verified on macOS; WinUI 3 implemented pending Windows host verification; GTK4 unimplemented. |
| TextBlock / TextArea / TextBox / PasswordBox | ✅ | ✅ | ⬜ | Native text and secure-entry paths are implemented; PasswordBox preserves the AppKit system font cascade. |
| ScrollView | ✅ | ✅ | ⬜ | Native viewport with ElwindUI content host. |
| Button / CheckBox / RadioButton / ToggleSwitch | ✅ | ✅ | ⬜ | Roles, tri-state/group behavior, TwoWay state, and focus/default paths are implemented. |
| Dropdown / DropdownItem | ✅ | ✅ | ⬜ | Selection and dynamic item rebuilding are implemented. |
| MenuBar / Menu / MenuItem | ✅ | 🚧 | ⬜ | Native/custom menus and icon sources are implemented. WinUI 3 native MenuBar/context menu icons (System, Encoded, Rgba8, Vector, live replace/clear) are verified on Windows; custom-rendered menu raster icons render. `shortcut` follows the `ui_spec.md` grammar on WinUI 3 and AppKit ([#306](https://github.com/puchinya/elwindui/issues/306)). A `MenuItem` / `MenuBarItem` belongs to one `Menu` / `MenuBar` at a time, enforced by Core before any native change ([#323](https://github.com/puchinya/elwindui/issues/323)); on AppKit the rejected add/insert leaves both `NSMenu`s unchanged and the moved item keeps its `NSMenuItem` (macOS host run, [#316](https://github.com/puchinya/elwindui/issues/316)). |
| PopupSurface / `context_popup` | ✅ | 🚧 | ⬜ | Auto-flip placement, light dismiss, deferred content, environment propagation, and teardown ordering are implemented; Windows runtime remains pending. |
| TabView / TabViewItem | ✅ | ✅ | ⬜ | Page switching only, with OS-standard tabs: AppKit `NSTabView`, WinUI 3 `TabView` with add/close/drag/reorder off; no add/close API ([#334](https://github.com/puchinya/elwindui/issues/334)). Hosted page activation and native child reconciliation are implemented. A `TabViewItem` belongs to one `TabView` at a time ([#323](https://github.com/puchinya/elwindui/issues/323)). Windows build, tests and real-input runtime are verified ([#350](https://github.com/puchinya/elwindui/issues/350), case `tests/e2e/tabview-native-custom.md`): no add/close affordance, `Ctrl+F4` and tab drag do nothing, insert/remove keeps one selected page; middle-click does nothing ([#353](https://github.com/puchinya/elwindui/issues/353)). Tab headers are not exposed to UIA (tab semantics are outside the current accessibility slice). |
| Rectangle / Ellipse / Path / Image | ✅ | ✅ | ⬜ | Backend-neutral self-rendered controls. On AppKit an image fill is drawn only without rotation or scale, a gradient stroke uses its first stop, and an image stroke is drawn black. |
| IconElement / IconSourceElement | ✅ | ✅ | ⬜ | Backend-neutral icon values and rendering paths. |
| CustomTabView / CustomTabViewItem / CustomGridSplitter | 🚧 | 🚧 | ⬜ | Templated custom controls, retained content, selection, pointer gestures, and Grid-aware splitter semantics are implemented; platform runtime interaction remains incomplete. |
| ControlTemplate / ContentPresenter | ✅ | ✅ | ⬜ | Typed first-application selection and logical/visual separation are implemented; runtime re-template and related advanced features remain out of scope ([#83](https://github.com/puchinya/elwindui/issues/83)). |

## Current gaps

- Runtime re-template, per-instance template properties, `TemplatePart`, and `VisualState` are not implemented.
- `tooltip` is implemented for NativeControl descendants, not backend-neutral self-rendered elements.
- Native control support has no GTK4 implementation.
- Every native builtin (`Button`, `Window`, `CheckBox`, `RadioButton`, `Slider`, `ToggleSwitch`, `TextBox`, `TextArea`, `PasswordBox`, `Dropdown`/`DropdownItem`, `ScrollView`, `TabView`/`TabViewItem` and the `Menu` family) is now a Core-owned Component over backend peers ([#313](https://github.com/puchinya/elwindui/issues/313)). Their AppKit peers build and pass the workspace tests on macOS, and the macOS host verification is complete ([#316](https://github.com/puchinya/elwindui/issues/316); the defects it found, [#329](https://github.com/puchinya/elwindui/issues/329), [#330](https://github.com/puchinya/elwindui/issues/330), [#337](https://github.com/puchinya/elwindui/issues/337), [#338](https://github.com/puchinya/elwindui/issues/338) and [#341](https://github.com/puchinya/elwindui/issues/341), are fixed); ScrollView scrolls and clips on the macOS host, and content inside an AppKit `TabView` or `ScrollView` is reachable through accessibility ([#330](https://github.com/puchinya/elwindui/issues/330)), and Return fires a default `Button` on AppKit even while ElwindUI content is first responder ([#329](https://github.com/puchinya/elwindui/issues/329)).
- `Slider` `step` ([#321](https://github.com/puchinya/elwindui/issues/321)): Core snaps user changes for every backend. On Windows, WinUI 3 pointer and arrow-key changes are verified to land on the step grid; an unset step is now continuous instead of WinUI's default 1. On AppKit a dragged step slider settles on the grid without oscillation, and with keyboard navigation on, a focused slider moves by its native increment when continuous and by exactly one step per arrow key when stepped (macOS host run, [#341](https://github.com/puchinya/elwindui/issues/341)).
- `NavigationHost`, `VirtualList`, and `ErrorBoundary` are not part of the 0.1.0 public control surface ([#85](https://github.com/puchinya/elwindui/issues/85)).
- Additional controls remain backlog items until their public contract and design are approved.

## Verification state

The controls demo and control-template demo exercise the supported AppKit paths, while Core and codegen tests cover the backend-neutral semantics and RenderTree descendants. WinUI 3 verification uses Windows UI Automation and real input; GTK4 is unavailable. Verification commands remain authoritative in [`../agents/testing.md`](../agents/testing.md).
