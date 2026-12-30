# WinUI3 Native E2E

Windows-specific rules for native E2E. Read [`e2e.md`](e2e.md) first: it owns tester routing, the
instruction sheet, retry limits, result classification, and evidence.

## Prerequisites and `doctor`

```powershell
winget install Microsoft.winappcli --source winget
```

Run `windows-ui-driver.ps1 doctor` once per session and record its `winapp_version`,
`session_id`, and `input_desktop_probe`. A missing `winapp` is `category: "tool_error"` with the
install command above -- that state blocks native E2E; it is not silently worked around with
another automation framework.

Run every driver invocation as a normal non-elevated user on an unlocked interactive desktop,
outside any agent sandbox; see [`winui3.md`](winui3.md). Sandbox-only failures (missing interactive
desktop, package/App Runtime access errors) are not product failures until reproduced in host
context.

## Choosing UIA or real input

Prefer UIA pattern commands (`invoke`, `get-value`, `set-value`, `wait-for`) over real input wherever they
test the intended behavior; they need no foreground and run headless. Reserve real input
(`point-click`, `drag`, `send-keys`) for what actually requires it (see the driver
[`README.md`](../../tools/windows-ui-driver/README.md)'s "UIA vs. real input" section).

A freshly appeared HWND does not guarantee that its UIA tree is populated. Wait for a known element
before the first UIA action.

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

## Driver-specific classification

The shared results in [`e2e.md`](e2e.md#result-classification) apply. In driver output,
`environment_blocker` and `tool_error` mean BLOCKED. `no_interactive_desktop` and an unrecoverable
`foreground_not_target` are always BLOCKED, never FAIL.

## Timed drag

For a continuous mouse drag whose movement duration is part of acceptance, use the external
`winapp ui drag --duration-ms 4000` capability through the repository driver. `--hold-ms` and
`--dwell-ms` are stationary phases and do not prove movement duration. Record the backend's
`actualMovementDurationMs` (which excludes hold and dwell), `requestedDurationMs`, and
`moveStepCount`; a requested value alone is not evidence. If using the approved pinned
`puchinya/winappCli` v0.6.1 fork, also record its commit SHA, executable SHA-256, and version.
Upstream `winapp` 0.6.1 rejects `--duration-ms`; set `ELWINDUI_WINAPP_PATH` to the fork build and
confirm `doctor` reports `capabilities.drag_duration_ms: true` (plus `winapp_sha256`) before the
case, otherwise the timed drag is BLOCKED, not FAIL.

## Middle click

A middle-button click (for example "middle click does nothing") uses
`point-click --hwnd <hwnd> --x <x> --y <y> --button middle`, the driver's bounded middle-click
exception (`winapp` has no middle-button verb). Its `success: true` proves only that one
MIDDLEDOWN/MIDDLEUP pair was inserted while the point hit-tested to the verified-foreground target;
the case PASS still needs the observed postcondition. An `environment_blocker` with `hit_root`
means another window covers the point -- clear it and retry, never classify it as FAIL. Before a
"nothing happens" row, run `tools/windows-ui-driver/tests/live-middle-click.ps1` once on the host
as the positive delivery control and keep its JSON with the evidence.

## Timed animation capture

When acceptance needs frames or element positions a few hundred milliseconds apart (for example
the layout reflow cases in `tests/e2e/layout-reflow-animation.md`), use the driver's
`capture-sequence` command instead of separate `capture-window`/`search` calls, whose process
startup alone takes 2–3 s each. Resolve buttons and elements in the same step list before the
first click, and use plain `sleep` steps for timing. See the driver README for the step format.

## Native pointer cancellation

The driver has one bounded exception (Issue #267) for the native stimulus that `winapp` cannot express:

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

## Evidence

```powershell
$Root = git rev-parse --show-toplevel
$Issue = <owning-issue-number>
$HeadShort = (git rev-parse --short=12 HEAD)
$RunId = (Get-Date -AsUTC).ToString('yyyyMMddTHHmmssZ')
$Run = "$Root\.agent-state\issues\$Issue\e2e\$HeadShort\$RunId"
New-Item -ItemType Directory -Force -Path $Run | Out-Null
```

In addition to the shared fields, record `winapp --version` and the target HWND.

## Command illustration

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
