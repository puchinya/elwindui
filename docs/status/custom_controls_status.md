# Custom controls status

Snapshot: 2026-09-06. The public contract is [`../specs/custom_controls_spec.md`](../specs/custom_controls_spec.md); durable design is indexed in [`../design/README.md`](../design/README.md).

## Current implementation

- `elwindui-custom-controls` is a separate consumer crate with Core and macro runtime dependencies. `CustomTabView`, `CustomTabViewItem`, and `CustomGridSplitter` are typed `#[elwindui::component]` controls with the required Control/ContentControl inheritance.
- Templates use Grid, HorizontalLayout, Rectangle, TextBlock, and IconSourceElement. Chrome is composed through ordinary template visuals rather than duplicated direct rendering; CustomGridSplitter presents Fluent-style neutral, hover/focus, and pressed states while preserving its six-logical-pixel natural surface.
- CustomTabView owns typed ordered items and TwoWay selection. Retained presenters preserve item identity and keep logical contents attached while selection changes; the inherited `ContentControl::content` remains the logical page slot.
- An optional add button (`show_add_button`) with advisory `on_add_request`, and declarative `on_add_request`/`on_close_request`, are implemented ([#334](https://github.com/puchinya/elwindui/issues/334)); `examples/notepad` uses CustomTabView for its documents. Add/close requests, the add button's UIA Button/Invoke, and Notepad's add/close/last-document behavior are verified on Windows ([#350](https://github.com/puchinya/elwindui/issues/350)); non-selected pages are collapsed (each in a private page wrapper), so they take no part in rendering, input or focus while their state and native controls are kept; verified on Windows with CT-05/CT-06 ([#350](https://github.com/puchinya/elwindui/issues/350)).
- The tab palette and close/pin glyphs follow the effective platform appearance when the foreground is the platform default, including live system appearance switches (AppKit and WinUI 3, [#347](https://github.com/puchinya/elwindui/issues/347), [#370](https://github.com/puchinya/elwindui/issues/370)).
- The selected tab, the strip's baseline and the content frame join as one outline in the generic and Docking presentations ([#456](https://github.com/puchinya/elwindui/issues/456)), checked on macOS at 2x in light and dark, Top and Bottom, with an overflowing strip and with hover. When the boundary lies between two device pixels, a faint one-device-pixel line remains under the outline's feet, because layout does not round to pixels. Not checked on a Windows machine.
- `CustomListView` ([#416](https://github.com/puchinya/elwindui/issues/416)) is implemented on the lazy `for`: rows are built on demand, with single selection, keyboard and wheel scrolling, its own scrollbar, and List/ListItem semantics. Covered by Core-level tests from a downstream crate; `custom-controls-demo` has a 1,000-row page (`--list` opens it alone). Its wheel input, UIA projection and appearance are not verified on Windows ([#419](https://github.com/puchinya/elwindui/issues/419)).
- Close presentation, tab drag cancellation/reentrancy, Grid-aware splitter resizing, weak callbacks, content replacement/removal, pointer capture, and IconSourceElement realization are implemented.
- The component override bridge, source-local module topology, explicit public type exports, weak-owner callback lifetime, paint-only close-glyph updates, and cross-crate generated shape forwarding are implemented.
- `examples/custom-controls-demo` provides an AppKit sample covering tab selection, advisory add and close requests, tab dragging, and splitter-driven pane resizing.
- Docking integration is implemented in the separate `elwindui-docking` crate; this crate remains the reusable custom-control layer.
- Custom controls consume the common Core pointer cancellation and capture-loss semantics; this crate does not add a separate public capture API.

## Current gaps and follow-up

- Native runtime interaction for CustomTabView, CustomTabViewItem, and CustomGridSplitter is not established for every target backend.

## Verification state

Focused custom-control, external declarative-content, formatter, workspace build/check/test, and warning-regression verification passes on the current implementation. Final-head AppKit runtime interaction for CustomGridSplitter and Docking splitter resizing is verified on the current implementation. WinUI3 and GTK4 runtime interaction remain unverified.
- Accessibility (#359, #449): the control is a `TabList`; its tabs are exposed as `Tab` (header, selected state, Activate/Select), each shown close slot as a Button named "Close <header>", and only the selected page's content; verified in Core tests and on macOS (notepad, custom-controls-demo AX trees). WinUI 3 exposes tabs with the UIA `TabItem` control type and SelectionItem (#364); verified on Windows (notepad, custom-controls-demo UIA: TabItem, IsSelected, Select, close Invoke). The enclosing `TabList` (UIA `Tab`) has not been run on a Windows host yet ([#450](https://github.com/puchinya/elwindui/issues/450)).
