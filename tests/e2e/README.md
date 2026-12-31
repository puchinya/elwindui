# End-to-end tests

`tests/e2e/` is the canonical repository location for durable product/application E2E cases.

## Ownership boundary

- Product/application E2E cases and their durable fixtures belong under `tests/e2e/`.
- Platform UI drivers remain under `tools/macos-ui-driver/` and `tools/windows-ui-driver/`.
- Driver self-tests remain colocated with the driver and are not product E2E cases.
- Temporary Issue investigation/evidence belongs under `.agent-state/issues/<issue>/`, not here.

## Cross-platform rule

When AppKit and WinUI3 verify the same backend-neutral behavior, use one shared scenario definition.
Do not maintain separate logically equivalent platform-specific test cases merely because the
underlying driver commands differ.

Platform-specific execution glue may differ where required, but product acceptance semantics and
expected results remain shared.

## Shared case compilation contract

The durable backend-neutral case is the source for a future deterministic compiler and reusable
plan. Declared case, runner, backend, driver, and compiler dependencies determine plan
invalidation; an unrelated repository HEAD change does not invalidate an otherwise unchanged
plan. A cached plan permits reuse of plan structure only: every run reacquires runtime identifiers
such as PID, window identity, geometry, DPI/monitor state, and AX/UIA element identity, and creates
fresh immutable evidence bound to the tested HEAD and runtime environment. Visual parameters and
assertions must use explicit bounded checkpoints rather than implicit image rediscovery. The
architecture and current-vs-planned boundary are defined in
[`native_e2e_orchestration_design.md`](../../docs/design/tools/native_e2e_orchestration_design.md).

## Adding a durable E2E case

A new durable case must:

1. live under `tests/e2e/`;
2. identify the product behavior being accepted;
3. define setup, actions, expected postconditions, and cleanup;
4. define which backends are required / supported;
5. use PASS / FAIL / NOT RUN / BLOCKED semantics;
6. use repository platform drivers instead of introducing another UI automation stack;
7. keep raw run evidence out of the repository unless workflow explicitly selects a small durable
   reviewer-facing subset.

Do not add permanent product E2E cases under `tools/`.

## Current state

Tab traversal through native TabView pages and ScrollView content is covered by
[`nested-host-tab-traversal.md`](nested-host-tab-traversal.md) (Issue
[#342](https://github.com/puchinya/elwindui/issues/342)).

The tabs of a native TabView in the accessibility tree are covered by
[`tab-view-accessibility.md`](tab-view-accessibility.md) (Issue
[#449](https://github.com/puchinya/elwindui/issues/449)).

The shared durable cases include
[`self-drawn-pointer-input.md`](self-drawn-pointer-input.md), the first backend-neutral product
scenario for real self-drawn pointer input. WinUI3 execution is required for Issue #236; AppKit
can consume the same semantics when that scenario is scheduled there. The accessibility case is
also designed for both AppKit and WinUI3 and is executed through the platform tester procedures.
Pointer cancellation and capture-loss verification is defined in
[`pointer-cancellation-capture-loss.md`](pointer-cancellation-capture-loss.md) for Issue
[#180](https://github.com/puchinya/elwindui/issues/180). It combines deterministic Core/custom-control
evidence, hosted-XAML invariant checks, and WinUI3 real-pointer evidence where applicable; not all
rows require real-pointer input. Native rows remain explicitly `PASS`/`FAIL`/`NOT RUN`/`BLOCKED`
according to the host and driver evidence actually obtained.
The former
`tools/windows-ui-driver/tests/theme-demo-e2e.ps1` (a Windows-only, product-specific smoke script)
was removed rather than kept as a placeholder. See
[`docs/agents/winui3-e2e.md`](../../docs/agents/winui3-e2e.md) and
[`docs/agents/appkit-e2e.md`](../../docs/agents/appkit-e2e.md) for the platform tester procedures a
the case is executed through. The executable fixture for this case is
`examples/accessibility-semantics-demo`.

The Docking native interaction parity case is
[`docking-native-parity.md`](docking-native-parity.md). It is required for Issue [#226](https://github.com/puchinya/elwindui/issues/226)
on WinUI3 and is reusable for AppKit invalidation/reruns. Its product semantics are backend-neutral;
GTK4 is not a native-floating acceptance backend while native Window support remains unavailable.

The WinUI.Dock visual and interaction fidelity case is
[`docking-winuidock-fidelity.md`](docking-winuidock-fidelity.md). Its WinUI3 matrix is required for
Issue [#285](https://github.com/puchinya/elwindui/issues/285); drag cases operate on one individual
Document and do not define a group-level drag operation.

The Window-lifetime case is [`window-lifetime.md`](window-lifetime.md). It uses
`examples/custom-controls-demo` for the generated caller-drop shape and reuses the real-input
mechanics from [`self-drawn-pointer-input.md`](self-drawn-pointer-input.md) rather than defining a
second click/drag protocol. AppKit execution is required for Issue [#259](https://github.com/puchinya/elwindui/issues/259).

Native TabView (page switching only) and CustomTabView add/close requests are covered by
[`tabview-native-custom.md`](tabview-native-custom.md); WinUI3 execution is owned by Issue
[#350](https://github.com/puchinya/elwindui/issues/350).

Native light/dark appearance after a Theme switch, including the clicked button's PointerOver and
Pressed states, is covered by [`native-appearance-theme-switch.md`](native-appearance-theme-switch.md);
WinUI3 execution is owned by Issue [#370](https://github.com/puchinya/elwindui/issues/370).
