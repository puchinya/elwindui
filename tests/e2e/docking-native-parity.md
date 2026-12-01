# Docking native interaction parity

Issue [#226](https://github.com/puchinya/elwindui/issues/226) durable, backend-neutral product E2E
case. WinUI3 execution is required for #226. AppKit reuses this case for the explicit #259 subset
when shared-runtime changes invalidate or extend its native Docking evidence. GTK4 is not a
native-floating acceptance backend while native Window support is unavailable.

This case accepts product behavior, not driver return values. Native execution follows
[the platform tester guide](../../docs/agents/winui3-e2e.md) or
[AppKit tester guide](../../docs/agents/appkit-e2e.md), and uses the checked-in platform driver.
Accessibility discovery is platform-mapped: Windows uses UIA and AppKit uses AX. Real mouse input
is required for self-drawn clicks, drags, splitter gestures, capture continuity, and right-click
context requests.

## Platform mapping

- Windows native window identity is an HWND from the Windows UI driver. AppKit native window
  identity is the CGWindowID returned by `macos-ui-driver list-windows`.
- Windows-specific timed-drag requirements in DNP-18/19 remain Windows-only and are not #259
  acceptance. AppKit rows use the AppKit tester procedure and current native geometry.
- DNP-13 retains the existing Windows tolerance `max(2 px, ceil(2 * dpi / 96))`. On AppKit,
  compare model/native logical coordinates after the backend's coordinate conversion with a tolerance
  of 2 logical points independently for left, top, width, and height.
- DNP-25 selects the deterministic backend regression for the platform being accepted.

Coordinates come from fresh native window geometry and visible target geometry immediately before
each action. Reacquire native IDs and geometry after every topology, move, resize, dock, undock,
create, or close operation.

## Result vocabulary

Every row is exactly one of:

- PASS — the action reached the product and the required application/window/model-visible
  postcondition was observed.
- FAIL — the native action reached the product but the postcondition was wrong.
- NOT RUN — the action or required evidence was not executed or collected.
- BLOCKED — a host, tool, session, security, foreground, or equivalent capability prevented
  exercising the product.

A driver success: true is never product PASS. A controlled retry is allowed at most once, only
after restoring the row's documented precondition.

## Fixture and common rules

Use examples/docking-demo without adding public Docking API. Its authored controls are the
capability fixture:

- Error List: can_close = false.
- Output: can_float = false.
- Git Changes: can_dock = false.
- Document A and Document B: can_pin = false.
- Solution Explorer and Terminal: positive controls for permitted operations.

Each independent reset restores the authored layout through the normal demo action. Use fresh
screenshots when self-drawn chrome is not exposed through platform accessibility (UIA on Windows
or AX on AppKit). Capture popup/context overlays with the screen-capture mode. Do not infer a
product result from a button/menu action alone.

Store immutable evidence in
.agent-state/issues/<owning-issue>/e2e/<head-short>/<run-id>/. Each run records repository HEAD,
origin/master, platform version/build/session, application and driver versions, one doctor result,
PID, all live native window IDs with geometry (HWND on Windows or CGWindowID on AppKit), action JSON,
required screenshots, numeric snapshot bounds, splitter displacement/duration/tool capability,
native-close/removal window-ID sets, row result, and cleanup forced=true|false.

Cleanup terminates every launched process through the repository driver with the documented
timeout, including blocked and failed runs. Do not overwrite an earlier run directory.

## DNP-01 — rapid tab selection

Setup: reset the authored layout with Document A selected.

Action: perform 20 alternating real clicks on the exact visible Document B and Document A headers,
without artificial delay beyond driver command completion. Re-resolve target geometry when layout
changes.

PASS requires every delivered click to leave a valid selected page, the final page to match the
final clicked header, no duplicate/ghost content, crash, hang, or unintended reorder, and a
responsive main window.

Judge the selected page from the visible page body (`Document A editor` / `Document B editor`)
together with the selected header, never from the active-item status or marker alone: selection
and the active item are distinct. Windows diagnostic evidence for repeated DNP-01 sessions is
indexed in [`docs/issues/282-dnp01-windows-mismatch/evidence/`](../../docs/issues/282-dnp01-windows-mismatch/evidence/README.md).

## DNP-02 — same-group reorder

Setup: reset with visible header order Document A, Document B.

Action: real-drag Document B into the left half of Document A's header.

PASS requires visible header order Document B, Document A; both pages present; the dragged item
active; and one valid layout change. A split into another group is not PASS.

## DNP-03 — cross-group Center

Drag a dockable document tab into the center/header insertion region of another group.

PASS requires that it becomes a tab of that destination group at the resolved insertion position
and that no split is created.

## DNP-04L/T/R/B — group-relative Split targets

From reset, run four independent subcases. Drop a dockable item on the intended Left, Top, Right,
or Bottom compass cell drawn for an interior destination group.

PASS requires a visible new pane on the requested side of that destination group.

## DNP-05L/T/R/B — surface-root Dock targets

From reset, run four independent subcases. Drop a dockable item on the main DockSurface root-edge
target drawn for Left, Top, Right, or Bottom.

PASS requires the new pane to attach at the requested surface-root edge, taking half of the
surface on that axis, not merely split relative to the nearest group.

## DNP-06 — item tear-out and outside-bounds continuity

Real-drag a floatable tab from the main window to a valid usable-desktop point outside the main
HWND.

PASS requires the drag to complete after leaving the source bounds, exactly one new floating HWND,
visible/interactable item content there, and a usable source main window.

## DNP-08 — main to existing floating

Create one floating target, then real-drag a dockable item from main into its Center target.

PASS requires the item to join the floating group and both main and floating HWNDs to remain usable.

## DNP-09 — floating to main

Real-drag a dockable item from a floating HWND into a main-window Center or valid root target.

PASS requires the item in main, the floating source to update or disappear when emptied, and no
stale source HWND. After every move, resize, dock, undock, close, or other topology change,
rediscover the live HWND set and target geometry; an invalidated cached HWND is not by itself a
BLOCKED result. The chosen main target must also be visibly reachable and not covered by the
source floating HWND; if a setup places the source over that target, restore the setup before
classifying the action. If a delivered native move leaves the logical floating root without its
required live native HWND, classify the row FAIL.

## DNP-10 — floating to floating

Create two independent floating HWNDs. Real-drag a dockable item from floating A into floating B.

PASS requires A to update/disappear when emptied, B to contain the item and remain interactive,
page identity to be preserved, and the main process to survive.

## DNP-11 — simultaneous floating windows

Maintain at least two non-empty floating windows concurrently.

PASS requires the main HWND and both floating HWNDs to be enumerated and each to accept an
interaction affecting only its expected state.

## DNP-12 — native floating-window move/resize callback

Move and resize one native floating window using the platform's real window controls. On Windows,
use the repository Windows UI driver/window controls against the current HWND. On AppKit, move the
current floating window with a real mouse drag of its title bar using `macos-ui-driver drag`, then
resize it with `macos-ui-driver resize` against its current CGWindowID. Reacquire the current
native window ID and geometry before each action and after every topology change; do not imply a
generic AppKit `move-window` command.

PASS requires native OS-reported bounds to change, subsequent Docking save/snapshot behavior to
reflect the new logical bounds, and no duplicate floating root/window. On AppKit, the native
callback/model comparison must show one logical model update and no same-bounds reentrant native
write-back.

## DNP-13 — snapshot A/B/C native bounds persistence

1. Place a native floating window at geometry A and record its current native window ID and OS bounds.
2. Save a snapshot through the normal demo action without persisting HWND, CGWindowID, or native-object identity.
3. Move/resize the native floating window to materially different geometry B using the platform mechanics in DNP-12.
4. Restore the snapshot.
5. Reacquire the current native window ID and record geometry C.

PASS requires B materially different from A; C matching A for left/top/width/height within the
platform tolerance defined above; and restored content/selection remaining interactive. Windows
maps native identity to HWND and retains the existing DPI-aware pixel tolerance. AppKit maps native
identity to CGWindowID and compares logical coordinates after backend conversion with an independent
2-logical-point tolerance for left, top, width, and height. Neither identity is snapshot state.

## DNP-14 — capability gates

Run independent resets as needed.

- Error List: Close cannot remove it.
- Output: item tear-out/Float cannot create a floating root.
- Git Changes: docking into another group/root is rejected.
- Document A or Document B: Auto Hide / Pin is disabled or rejected.
- Terminal or Solution Explorer: corresponding permitted operations succeed as positive controls.

PASS requires every rejected operation to make no structural change and no fallback placement or
stale preview.

## DNP-15 — auto-hide, open, and pin back

Use Solution Explorer. Request Auto Hide / Pin, activate its auto-hide strip item, observe the
side-aware overlay, then use the visible pin affordance to dock it again. Accessibility discovery is
platform-specific: Windows uses UIA and AppKit uses AX. Auto-hide chrome may be self-drawn and
need not be exposed through either mechanism; when the platform accessibility tree does not expose
the strip or overlay, use a fresh whole-screen capture plus current native-window geometry to
identify and real-click the visible target. Non-discoverability alone is not BLOCKED.

PASS requires one overlay, an interactive item, and a pin-back that docks the item at the root edge
of its strip's side as the active item, without duplication. If the normal action is delivered but the required strip/overlay is absent,
classify FAIL; classify BLOCKED only when host/tool/capture conditions prevent identifying or
clicking a visually present target after the required fallback.

## DNP-16A/B/C/D — context close actions

Each subcase starts from reset:

- A: Close on one closeable tab.
- B: Close Others.
- C: Close Tabs to Left.
- D: Close Tabs to Right.

Open the context menu with a real right click. Select the exact native menu item by unique UIA
match when available; otherwise capture the screen and real-click the identified menu row. If
neither location is reliable, classify the subcase BLOCKED.

PASS requires exactly the expected tabs to disappear and protected tabs to remain.

## DNP-17 — context menu native lifetime

Open a tab context menu, let the originating pointer command return, then activate one permitted
action.

PASS requires the native menu to remain valid, exactly one callback delivery, a successful action,
and a healthy process. Do not add a strong callback cycle.

## DNP-18 — column-resize Splitter native drag

Perform a normal real-mouse short drag as a regression control.

PASS for the short control requires the boundary to move by a non-zero expected x displacement and
the persisted model not to jump again on release.

Then perform a genuinely continuous left-mouse tracking run using `--duration-ms 4000` if the
approved driver/tool version can express it. On Windows this needs `doctor` to report
`capabilities.drag_duration_ms: true` (upstream `winapp` 0.6.1 reports `false`; use the approved
fork through `ELWINDUI_WINAPP_PATH` and record its commit, `winapp_sha256`, and version). PASS requires backend evidence with
`requestedDurationMs = 4000`, `actualMovementDurationMs >= 3000`, and `moveStepCount > 20`,
plus the live product postcondition. `--hold-ms` and `--dwell-ms` are not substitutes for
movement duration. If the approved tool cannot express the run, classify only the long-run subrow
BLOCKED with the exact version limitation and leave #226 open.

## DNP-19 — row-resize Splitter native drag

Same as DNP-18 for the orthogonal y-axis path, with the same `--duration-ms 4000`, backend timing,
continuous-tracking, and BLOCKED rule.

## DNP-20 — light/dark theme preservation

Create a non-default live layout with at least one moved or floating item. Switch light to dark
to light through normal demo controls and use bounded screenshot checkpoints.

PASS requires readable Docking chrome visibly following the selected theme, unchanged selection,
group ownership, floating HWND count, and layout topology, with no duplicate callbacks/windows.

## DNP-21 — native title-bar close, allowed

Float a closeable item and invoke its native window close request. Windows floating hosts with
the approved custom title region have no caption buttons: focus the current floating HWND and
send Alt+F4 through the platform driver. AppKit uses its native title-bar Close affordance and the
CGWindowID returned by `macos-ui-driver list-windows`. Rediscover the native identity before input.

PASS requires the request to be accepted; the native floating window to disappear; all contained
closeable items to be removed once; no stale second native floating window; a live process; and a
subsequent successful main-window selection/action.

## DNP-22 — native title-bar close veto

Float Error List and invoke the same native window close request described in DNP-21. Use the
platform identity mapping from DNP-21 (HWND on Windows, CGWindowID on AppKit).

PASS requires close veto, the native floating window to remain, all model contents to remain, no
partial item close, and main/floating UI to continue responding.

## DNP-23 — programmatic floating removal/redock

Float a permitted item, then use normal demo reset/restore behavior that removes the floating root
without clicking its title-bar Close.

PASS requires the stale native floating window and its native window ID to disappear, the item to
return to its expected authored/restored placement, no crash or use-after-free, and a subsequent
main interaction. The row is model-driven/programmatic removal, not native title-bar close.

## DNP-24 — repeated lifecycle and stale native-window check

Repeat create -> interact -> remove/close for a floating host at least three times, alternating
native close and programmatic removal.

PASS requires each `list-windows --pid <pid>` result to contain only the expected live native-window
identity set, with HWND on Windows or CGWindowID on AppKit; no accumulating native-window count; no
closed native window addressable as live; a successful final main interaction; and normal final
process termination without force.

## DNP-25 — composed exactly-once Window-release evidence

Native part: DNP-21, DNP-23, and DNP-24 must PASS.

Deterministic Windows part: run
cargo test -p elwindui-backend-winui3 hosted_button_text_and_window_lifecycle_regressions_work
and retain the Docking deterministic tests for stable host identity, veto, one-host close, and
redock. Deterministic AppKit acceptance instead runs
`cargo test -p elwindui --features backend-appkit --test window_lifetime_appkit` and the relevant
`elwindui-docking` floating-host/veto/redock tests.

PASS requires both layers. Do not invent a second runtime trace solely to expose the private app
registry unless an observed defect requires such instrumentation and design approves it. Report
exactly one four-state DNP-25 result, derived from the required native rows and deterministic
evidence; do not replace it with descriptive partial prose.

## Cleanup and reporting

The tester does not edit product code, durable case definitions, Issue/PR state, or commit/push.
Failure diagnosis and any architecture-preserving repair belong to the main agent. Required native
rows are not considered complete until the action-delivery record and product postcondition
evidence are both present.

The #226 final matrix must report DNP-01 through DNP-25 as PASS, FAIL, NOT RUN, or BLOCKED. Any
FAIL, NOT RUN, or BLOCKED required row prevents claiming Issue #226 completion. For Issue #259,
report exactly DNP-12, DNP-13, DNP-15, DNP-21, DNP-22, DNP-23, DNP-24, and DNP-25 with the same
four-state vocabulary; do not imply that AppKit DNP-01..25 was executed.
