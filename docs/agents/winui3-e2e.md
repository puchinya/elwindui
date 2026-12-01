# WinUI3 Native E2E Tester Guide

This is the complete tester workflow, fixed instruction-sheet format, and non-authoritative driver
command illustration for native WinUI3 GUI acceptance. It is separate from
[`winui3.md`](winui3.md), so a fresh clone contains the complete tester workflow. Raw GUI logs
remain Issue-scoped evidence under `.agent-state/issues/<issue>/e2e/<head>/<run-id>/`; a small
reviewer-facing result set may be committed when the owning Issue requires durable evidence.

The shared native E2E orchestration target, including reusable plans, runtime-value boundaries,
vision checkpoints, animation capture, budgets, and classification, is defined in
[`native_e2e_orchestration_design.md`](../design/tools/native_e2e_orchestration_design.md). This
guide remains the current WinUI3 operational authority until that shared runner is implemented.

## Codex and Claude Code routing and tester ownership

This routing is provider-neutral: Codex and Claude Code use the same bounded tester contract,
instruction-sheet structure, evidence obligations, retry rules, and PASS/FAIL/NOT RUN/BLOCKED
semantics. Only the selected tester model and each provider's own sub-agent mechanism differ.

```text
Codex target:  gpt-6-luna, reasoning effort explicitly medium
Claude Code:  Claude Haiku 5.5, normal/default reasoning configuration
              (do not enable extended thinking for routine E2E execution)
```

The Luna/medium line is the required routing policy, not proof of current enforcement. The parent
agent's reasoning effort must not be inherited as the effective child effort. When the provider
exposes it, run evidence should attest the effective tester model and effort. The repository does
not currently prove explicit Codex child-effort pinning; do not describe the policy as enforced or
invent a `.codex/config.toml` setting.

For every WinUI3 E2E request, the main agent must assign the real GUI execution to one bounded
tester sub-agent before invoking the driver itself, using its provider's own sub-agent mechanism.
The assigned tester owns the complete case and must not delegate again, commit, push, or change
Issue/PR state unless explicitly assigned; it must not modify product code, relax or reinterpret
acceptance criteria, or invent a replacement command/mechanism when the supplied instruction
conflicts with repository/host reality -- it stops the affected case and reports BLOCKED with the
exact conflict instead. The main agent reviews the source diff, evidence, and PASS/FAIL/NOT
RUN/BLOCKED classification before updating GitHub; failure diagnosis, architecture judgment,
remediation design, and product-code modification belong to the main agent, not the tester. If no
suitable sub-agent or GUI-capable execution path is available, report BLOCKED rather than
performing the E2E in the main agent. This routing gate still applies after context compaction and
when a GUI process is already running.

## External prerequisite and `doctor`

```powershell
winget install Microsoft.winappcli --source winget
```

Run `windows-ui-driver.ps1 doctor` once per session and record its `winapp_version`,
`session_id`, and `input_desktop_probe`. A missing `winapp` is `category: "tool_error"` with the
install command above -- that state blocks native E2E; it is not silently worked around with
another automation framework.

## Issue #267 native cancellation evidence

Issue #267 adds one bounded driver exception for the native stimulus that `winapp` cannot express:

```powershell
pwsh -NoProfile -File $D touch-cancel `
  --hwnd <hwnd> `
  --from-x <screen-physical-x> --from-y <screen-physical-y> `
  [--to-x <screen-physical-x> --to-y <screen-physical-y>] `
  [--hold-ms <0..2000>]
```

The command brings the visible target HWND to the actual foreground, injects one Windows touch
contact, keeps a bounded hold alive with UPDATE frames no more than 50 ms apart, and completes with
`POINTER_FLAG_CANCELED | POINTER_FLAG_UP`. The primary backend is the Windows 10 1809+
`CreateSyntheticPointerDevice` / `InjectSyntheticPointerInput` / `DestroySyntheticPointerDevice`
API. The legacy `InitializeTouchInjection` / `InjectTouchInput` path is fallback-only when the
modern entry point is unavailable or explicitly unsupported; error 87 remains `tool_error` and
must not be masked by RDP state or absent physical touch hardware. A physical touchscreen is not
required. It owns no contact/device state after exit. Normal mouse, keyboard, touch gestures, and
pen gestures remain external `winapp` operations.

For the native cancellation cases, create the run directory before launching the demo and set the
absolute trace path in the demo process environment:

```powershell
$env:ELWINDUI_WINUI3_POINTER_TRACE_PATH = '<absolute-run-directory>\pointer-trace.jsonl'
# Set only for the independent capture-loss case; it is ignored without the trace path.
$env:ELWINDUI_WINUI3_E2E_RELEASE_CAPTURE_ON_PRESS = '1'
```

The trace is append-only JSONL and records native event/source/forwarding/order/position/capture
records, including the actual success/failure of native capture release after the release call.
It does not claim a Core cancellation callback. The visible self-drawn demo exposes independent
Probe A and Probe B counters for
`pressed`, `moved`, `released`, `canceled`, `tapped`, `double_tapped`, `right_tapped`, plus the
last root position, screen position, and button. Exactly-once Core cancellation is established by
the native forwarded-event trace combined with the Probe canceled count. A canceled record must
visibly show `button=None`; driver `success: true` is never sufficient for product PASS. RDP/VM
injection API success alone is never native product evidence.

For PC-11 only, start the complete bounded `touch-cancel --hold-ms <bounded>` invocation as a
background PowerShell process, wait until the trace proves press acceptance and native capture,
then terminate the product normally. Reap the driver process on PASS, FAIL, and BLOCKED paths.

## Timed animation capture

When acceptance needs frames or element positions a few hundred milliseconds apart (for example
the layout reflow cases in `tests/e2e/layout-reflow-animation.md`), use the driver's
`capture-sequence` command instead of separate `capture-window`/`search` calls, whose process
startup alone takes 2–3 s each. Resolve buttons and elements in the same step list before the
first click, and use plain `sleep` steps for timing. See the driver README for the step format.

## Host-context execution

Run every driver invocation outside any agent sandbox, as a normal non-elevated user, on an
unlocked interactive desktop -- see [`winui3.md`](winui3.md). Sandbox-only failures (missing
interactive desktop, package/App Runtime access errors) are not product failures until reproduced
in host context.

## Fast execution rules

- Run `doctor` once per session, not once per case.
- Launch the already-built demo once and reuse one healthy PID/HWND for a compatible batch of
  cases. Refresh window geometry after move, resize, or any topology change (floating window
  create/close, dock/undock, monitor/DPI transition) -- never reuse a stale coordinate.
- Prefer UIA pattern commands (`invoke`, `get-value`, `set-value`, `wait-for`) over real input wherever they
  test the intended behavior; they need no foreground and run headless. Reserve real input
  (`point-click`, `drag`, `send-keys`) for what actually requires it (see the driver
  [`README.md`](../../tools/windows-ui-driver/README.md)'s "UIA vs. real input" section).
- Use one controlled retry at most, only after restoring foreground, target identity, geometry, and
  the expected precondition. After a second abnormal result, classify a behavior mismatch as FAIL,
  a host/session/security/foreground condition as BLOCKED, and an unexecuted case as NOT RUN.
- Keep stdout and stderr separate. A summary without the required numeric/window evidence or
  screenshot is NOT RUN, never PASS.

For a continuous mouse drag whose movement duration is part of acceptance, use the external
`winapp ui drag --duration-ms 4000` capability through the repository driver. `--hold-ms` and
`--dwell-ms` are stationary phases and do not prove movement duration. Record the backend's
`actualMovementDurationMs` (which excludes hold and dwell), `requestedDurationMs`, and
`moveStepCount`; a requested value alone is not evidence. If using the approved pinned
`puchinya/winappCli` v0.6.1 fork, also record its commit SHA, executable SHA-256, and version.
Upstream `winapp` 0.6.1 rejects `--duration-ms`; set `ELWINDUI_WINAPP_PATH` to the fork build and
confirm `doctor` reports `capabilities.drag_duration_ms: true` (plus `winapp_sha256`) before the
case, otherwise the timed drag is BLOCKED, not FAIL.

A middle-button click (for example "middle click does nothing") uses
`point-click --hwnd <hwnd> --x <x> --y <y> --button middle`, the driver's bounded middle-click
exception (`winapp` has no middle-button verb). Its `success: true` proves only that one
MIDDLEDOWN/MIDDLEUP pair was inserted while the point hit-tested to the verified-foreground target;
the case PASS still needs the observed postcondition. An `environment_blocker` with `hit_root`
means another window covers the point -- clear it and retry, never classify it as FAIL. Before a
"nothing happens" row, run `tools/windows-ui-driver/tests/live-middle-click.ps1` once on the host
as the positive delivery control and keep its JSON with the evidence.

## Fixed tester instruction-sheet format

The main agent must give the tester a concrete, case-scoped instruction sheet, not a request to
design a plan. Every sheet has these five sections in this order:

1. **Scope and prohibitions** -- exact cases, completion ownership, no re-delegation/commit/push/
   Issue-PR update.
2. **Fixed setup** -- clone-relative driver path, exact `doctor`/`launch` commands, one-PID/HWND
   reuse rule, required host-context conditions.
3. **Exact actions** -- commands in execution order, fixed case-local coordinates/selectors, and
   placeholders only for values read from the immediately preceding command's own output.
4. **Expected results and stop rules** -- exact JSON fields, tolerances, and the conditions for
   PASS, FAIL, NOT RUN, or BLOCKED. Do not transfer design decisions to the tester.
5. **Evidence and cleanup** -- immutable per-run directory, required screenshots/numeric values,
   compact report shape, and the exact `terminate` command.

## Foreground and action grouping

`focus-window` is not a mandatory prerequisite for real-input commands (`point-click`, `drag`,
`send-keys --via send-input`) -- `winapp`'s own real-input verbs bring their target to the
foreground themselves as part of injecting input, and fail fast (`environment_blocker`) rather than
acting on the wrong window. This driver's own `focus-window` (a plain `SetForegroundWindow`) is
separately subject to Windows' anti-focus-stealing restriction when called from a non-interactive
process and was observed to reliably report `BLOCKED` in exactly that situation even against a
healthy, responsive target `winapp` could still act on correctly. Use it only as an explicit
diagnostic, or for a case whose own subject is foreground behavior. UIA-pattern commands need no
foreground at all -- they run headless. For real input, deliver the action immediately after
resolving the exact HWND from the most recent `list-windows`/`search`.

## Window-relative coordinates

Custom/self-drawn `point-click`/`drag` coordinates are never portable desktop-global constants.
Derive them from the most recent `list-windows`/`search` result immediately before the action:

```text
screen_x = current_window.left + case_local_x
screen_y = current_window.top  + case_local_y
```

Recompute after every move, resize, or topology change; never reuse a coordinate captured before a
preceding UIA action or focus change.

## Immutable evidence

```powershell
$Issue = <owning-issue-number>
$HeadShort = (git rev-parse --short=12 HEAD)
$RunId = (Get-Date -AsUTC).ToString('yyyyMMddTHHmmssZ')
$Run = "$Root\.agent-state\issues\$Issue\e2e\$HeadShort\$RunId"
New-Item -ItemType Directory -Force -Path $Run | Out-Null
```

Record repository HEAD, `origin/master`, Windows version/build, `winapp --version`, `doctor`
output, PID/HWND/geometry, and every action's JSON result and required screenshot under that run
directory. Never overwrite an earlier run's directory.

## PASS / FAIL / NOT RUN / BLOCKED

- **PASS** -- the action was delivered/executed and the required application postcondition or
  evidence was actually observed (a driver command's own `success: true` is not sufficient by
  itself -- see the design doc's Section 5).
- **FAIL** -- the action reached the product (delivered input, or a UIA command that resolved its
  target) but the resulting product state was wrong.
- **NOT RUN** -- the case, or its required evidence, was never executed/collected.
- **BLOCKED** -- a host/tool/session/security/foreground condition (`environment_blocker`,
  `tool_error`) prevented the action from exercising the product at all. `no_interactive_desktop`
  and an unrecoverable `foreground_not_target` are always BLOCKED, never FAIL.

## Cleanup

Always end a batch with `terminate --pid <pid> --timeout 5`, even after an abnormal result, and
record whether it needed to force-kill. Do not leave a healthy launched app running after a
completed run.

## Durable case ownership

This guide owns the WinUI3 tester procedure, not the set of permanent product E2E cases. Durable
product/application E2E scenarios originate under [`tests/e2e/`](../../tests/e2e/README.md); this
driver and guide only execute them. Do not create WinUI3-only permanent product scenarios under
`tools/windows-ui-driver/` or this `docs/agents/` guide.

## Shared orchestration target

The future flow is durable case -> deterministic compiler -> reusable compiled plan/script ->
bounded shared runner -> WinUI3 driver -> structured result and immutable evidence. Unchanged
declared plan dependencies permit plan reuse, but runtime identifiers, geometry, visual evidence,
and PASS/FAIL results are reacquired for every run. The tester executes the prepared case and may
observe only explicit, bounded visual checkpoints; it does not redesign the sequence between
driver primitives. Execution and vision budgets are part of the future runner contract. No shared
runner, batch command, or plan-cache command is implemented by this guide.

## Executing a durable case

1. Select the durable case from `tests/e2e/`.
2. The main agent resolves that case into a fixed tester instruction sheet (the five-section format
   above), filling in the case's concrete setup/actions/expected-results/evidence.
3. The tester executes the instruction sheet through `windows-ui-driver.ps1`, per the fast
   execution and foreground rules above.
4. Evidence is stored under the owning Issue's run directory (see "Immutable evidence" above).
5. The tester returns PASS / FAIL / NOT RUN / BLOCKED for each case, per the classification above.
6. The tester does not modify the durable case definition during execution -- a case defect or gap
   is reported back to the main agent, not silently patched by the tester.

The following is a non-authoritative command illustration of driver mechanics, not a durable
product E2E test case:

```powershell
$Root = git rev-parse --show-toplevel
$D = "$Root\tools\windows-ui-driver\windows-ui-driver.ps1"
pwsh -NoProfile -File $D doctor
pwsh -NoProfile -File $D launch --path "$Root\target\debug\<example>.exe" --wait-window-timeout 10
# Read pid and window.hwnd from launch's own JSON output and reuse them for every following step.
pwsh -NoProfile -File $D wait-for --hwnd <hwnd> --selector Default --timeout-ms 5000
pwsh -NoProfile -File $D search --hwnd <hwnd> --query <element-name>
pwsh -NoProfile -File $D invoke --hwnd <hwnd> --selector <selector-from-search>
pwsh -NoProfile -File $D terminate --pid <pid> --timeout 5
```

A freshly-appeared HWND does not guarantee its UIA tree is populated yet -- wait for a known
element before the first UIA action rather than querying immediately. The process must terminate
without force under normal conditions; if force was required, report that explicitly. The tester
must not update Issue/PR state -- the main agent consumes the report and performs the GitHub
workflow.
