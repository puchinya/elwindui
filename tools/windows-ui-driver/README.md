# windows-ui-driver

A thin, repository-owned PowerShell adapter for Windows native E2E — process/window control, UI
Automation (UIA) inspection/actions, real mouse/keyboard input, and screenshot capture — for
`elwindui` (or any Windows app). It gives the repository a stable command surface while delegating
all UIA/input/capture work to the external Microsoft `winapp` CLI. See
[`docs/design/tools/windows_ui_driver_design.md`](../../docs/design/tools/windows_ui_driver_design.md)
for the architecture and [`docs/agents/winui3-e2e.md`](../../docs/agents/winui3-e2e.md) for the
operational tester procedure.

Shared backend-neutral case compilation, reusable-plan caching, vision checkpoints, result
classification, and animation-sequence policy belong to
[`native_e2e_orchestration_design.md`](../../docs/design/tools/native_e2e_orchestration_design.md).
This README remains responsible only for the Windows adapter command surface and its platform
mechanics.

## Prerequisite: `winapp`

This driver never vendors or auto-installs `winapp`. Install it once, manually:

```powershell
winget install Microsoft.winappcli --source winget
```

Verify with `doctor` (below). A missing `winapp` is reported as `category: "tool_error"` with this
exact install command, not a stack trace.

## `doctor`

Run this first. It reports `winapp`'s version, an input-desktop probe, and the current foreground
HWND -- but never claims real-mouse-input capability from environment inspection alone; that is
only proven by a live case whose application postcondition actually changed.

```powershell
pwsh -NoProfile -File .\windows-ui-driver.ps1 doctor
```

## Command examples

```powershell
$D = '.\windows-ui-driver.ps1'
pwsh -NoProfile -File $D launch --path C:\path\to\app.exe --wait-window-timeout 10
# --arg <value> is launch's repeated application-argument syntax (mirrors the AppKit driver's own
# repeated --arg form). Each occurrence's immediately following token is taken verbatim, in order,
# even one that itself starts with "--", so a launched app argument is never misread as a driver
# flag: --arg one --arg two --arg --some-app-option -> child argv ["one", "two", "--some-app-option"].
pwsh -NoProfile -File $D launch --path C:\path\to\app.exe --arg one --arg two --arg --some-app-option
# `launch` does not capture application stdout/stderr. Driver stdout remains reserved for the
# driver's single JSON result. If a durable case needs application logs, use an explicit
# case/application logging mechanism -- do not depend on implicit driver capture. External
# `winapp` stdout/stderr (for UIA/input/capture commands) are captured by the adapter and drained
# concurrently; that is a separate, short-lived-backend-only mechanism from `launch`.
pwsh -NoProfile -File $D list-windows --pid <pid>
pwsh -NoProfile -File $D focus-window --hwnd <hwnd> --timeout 3
pwsh -NoProfile -File $D search --hwnd <hwnd> --query "Ocean"
pwsh -NoProfile -File $D invoke --hwnd <hwnd> --selector <selector-from-search>
pwsh -NoProfile -File $D set-value --hwnd <hwnd> --selector <selector-from-search> --value "text with spaces"
pwsh -NoProfile -File $D point-click --hwnd <hwnd> --x <screen-x> --y <screen-y>
pwsh -NoProfile -File $D hover --hwnd <hwnd> --selector <selector-from-search> --dwell-ms 800
pwsh -NoProfile -File $D drag --hwnd <hwnd> --from-x <x1> --from-y <y1> --to-x <x2> --to-y <y2>
pwsh -NoProfile -File $D drag --hwnd <hwnd> --from-x <x1> --from-y <y1> --to-x <x2> --to-y <y2> --duration-ms 4000
pwsh -NoProfile -File $D touch-cancel --hwnd <hwnd> --from-x <screen-x> --from-y <screen-y> --to-x <screen-x> --to-y <screen-y> --hold-ms 250
pwsh -NoProfile -File $D capture-window --hwnd <hwnd> --output shot.png
pwsh -NoProfile -File $D capture-window --hwnd <hwnd> --output shot.png --capture-screen
pwsh -NoProfile -File $D move-window --hwnd <hwnd> --left 100 --top 100
pwsh -NoProfile -File $D resize-window --hwnd <hwnd> --width 800 --height 600
pwsh -NoProfile -File $D terminate --pid <pid> --timeout 5
```

Every command prints exactly one JSON object to stdout (`{"success": true, ...}` or
`{"success": false, "category": "...", "error": "..."}`) and sets the process exit code
accordingly (0/1). `category` is one of `tool_error`, `environment_blocker`, `target_error`,
`usage_error` -- see the design doc's Section 5 for the full boundary. A command's own
`success: true` proves only that the driver operation executed; it is never proof that the target
application’s state actually changed -- verify that separately (`search`/`get-value`/`wait-for`).

`drag --duration-ms <1..60000>` is a thin pass-through to external `winapp ui drag`. It controls
the real mouse movement interval only; `--hold-ms` is stationary before movement and
`--dwell-ms` is stationary at the destination before release. The external backend's
`requestedDurationMs`, `actualMovementDurationMs`, and `moveStepCount` fields are authoritative.
The driver does not contain a generic mouse injector; its only in-process input paths are the
bounded `touch-cancel`, `capture-sequence`, and middle `point-click` exceptions below.

### Timed drags need the approved `winapp` fork

Upstream `winapp` 0.6.1 (the winget/WindowsApps install) rejects `ui drag --duration-ms` with
`Unrecognized command or argument '--duration-ms'`. During this upstream capability gap, native
acceptance may use the approved `puchinya/winappCli` fork: branch `feature/mouse-drag-duration`,
commit `3131f97b9b74823e4cea91edcf07e143f862bc87` (based on v0.6.1). Build it with the fork's own
build script (see the fork README's build section), then point the driver at the published
`winapp.exe` for the session:

```powershell
git clone --branch feature/mouse-drag-duration https://github.com/puchinya/winappCli.git
git -C winappCli checkout 3131f97b9b74823e4cea91edcf07e143f862bc87
cd winappCli
.\scripts\build-cli.ps1 -SkipTests -SkipNpm -SkipNuGet -SkipMsix
$env:ELWINDUI_WINAPP_PATH = (Resolve-Path .\artifacts\cli\win-x64\winapp.exe).Path
pwsh -NoProfile -File <elwindui>\tools\windows-ui-driver\windows-ui-driver.ps1 doctor
```

`doctor` reports `winapp_path`, `winapp_sha256`, `winapp_version`, and
`capabilities.drag_duration_ms` (`true` for the fork, `false` for upstream 0.6.1, `"unknown"` when
`winapp ui drag --help` fails). A timed-drag case needs `drag_duration_ms: true`; record the fork
commit, `winapp_sha256`, and `winapp_version` with the native evidence. `ELWINDUI_WINAPP_PATH`
must otherwise point only at the contract-test fake.

## Middle `point-click`

```powershell
pwsh -NoProfile -File $D point-click --hwnd <hwnd> --x <screen-physical-x> --y <screen-physical-y> --button middle
```

`winapp` has no middle-button verb, so `--button middle` is the third bounded exception
(design doc §4.3). `--button left|right` stay `winapp ui drag <p> <p>` pass-throughs; any other
value is `usage_error`. The middle path requires `--hwnd` and Int32 physical-pixel coordinates
inside that window's rect (`usage_error` otherwise) and a visible target (`target_error`). It works
under thread-level per-monitor-v2 DPI awareness (not establishable: `environment_blocker`), then
requires an interactive desktop and verified foreground, re-reads the rect after activation, moves
the cursor to the point, and requires the point to hit-test to the target's own top-level window
(`WindowFromPoint` + `GetAncestor(GA_ROOT)`) -- any of these failing is `environment_blocker` with
no input sent; a covering window is reported as `hit_root`. It then sends DOWN and UP in one
`SendInput` call (a DOWN-only insertion gets one UP cleanup; rejections are `tool_error` with the
Win32 error) and never calls `winapp`. Success JSON has `button: "middle"`, `injection:
"driver-middle-click"`, `sequence: "down-up"`, `point`, `window_rect`, and `hit_root`; it is
injection evidence only, not a product PASS.

Host-context self-test (real desktop; not part of the deterministic suite):

```powershell
pwsh -NoProfile -File .\tests\live-middle-click.ps1 -EvidenceDir <dir>
```

It opens a fixture target window and checks that the target itself logs exactly one middle
down/up, then covers the point with a non-activating topmost overlay and checks that the driver
refuses with `environment_blocker` and the target logs nothing new.

## `touch-cancel`

`touch-cancel` is the repository-owned direct touch-injection exception. It exists for the
native cancellation evidence in Issue #267 because `winapp` has no canceled-contact verb and its
input commands are desktop-exclusive. The complete command surface is:

```powershell
pwsh -NoProfile -File $D touch-cancel `
  --hwnd <hwnd> `
  --from-x <screen-physical-x> --from-y <screen-physical-y> `
  [--to-x <screen-physical-x> --to-y <screen-physical-y>] `
  [--hold-ms <0..2000>]
```

It requires an unlocked interactive desktop and a visible target HWND, brings that HWND to the
actual foreground, and injects one bounded Windows touch contact: DOWN, an optional destination
UPDATE, keep-alive UPDATE frames no more than 50 ms apart while holding, then
`POINTER_FLAG_CANCELED | POINTER_FLAG_UP` at the latest point. The primary backend is the Windows
10 1809+ synthetic-pointer API (`CreateSyntheticPointerDevice` /
`InjectSyntheticPointerInput` /
`DestroySyntheticPointerDevice`). The legacy `InitializeTouchInjection` /
`InjectTouchInput` path is fallback-only when the modern entry point is unavailable or explicitly
unsupported; malformed modern frames and `ERROR_INVALID_PARAMETER` remain visible as
`tool_error`. A physical touchscreen is not required. The contact and all state end with the
invocation; there is no cross-command handle or persistent input daemon. The destination flags are
all-or-none.

Success JSON includes `hwnd`, `from`, `latest`, `hold_ms`, `sequence: "down-update-canceled"`,
`injection: "windows-touch"`, and `injection_backend` (`"synthetic-pointer"` or the legitimately
selected `"legacy-touch"` fallback). A diagnostic `remote_session` flag may be present, but RDP or
VM/API success is never product evidence by itself. Invalid coordinates or hold bounds are
`usage_error`, a gone/invalid HWND is `target_error`, unavailable desktop/foreground/access or
unsupported API is `environment_blocker`, and malformed native frames including error 87 are
`tool_error` with their Win32 error. Driver success is injection evidence only; the product's
native trace and visible demo postcondition are still required for E2E PASS.

## `capture-sequence`

```powershell
pwsh -NoProfile -File $D capture-sequence --hwnd <hwnd> --steps <steps.json> --output-dir <new dir>
```

Runs a bounded animation capture (design doc Section 10) in one process, so steps can be a few
hundred milliseconds apart instead of paying 2–3 s of process startup per driver command.
`--steps` is a JSON array of at most 200 steps (at most 50 captures), executed in order:

| op | fields | effect |
|---|---|---|
| `locate-button` | `name`, `as` | UIA Button by name; the rect is then confirmed in a fresh window capture (border on the top edge, dark label pixels inside) or the run fails; stores the center as point `as` |
| `locate-id` | `id`, `as` | UIA element by AutomationId; stores its center as point `as` |
| `cache` | `ids` | caches UIA elements by AutomationId for later `read` steps |
| `foreground` | — | `SetForegroundWindow`, then requires the target to be foreground (`environment_blocker` otherwise) |
| `click` | `at` or `x`,`y`, optional `label` | real left click; re-checks the foreground target first |
| `sleep` | `ms` (0..60000) | plain wait |
| `capture` | `name` | captures the window rect from the screen into memory; written as `<name>.png` at the end |
| `read` | `ids`, `name` | reads the cached elements' current bounds and names |

Locate/cache steps belong before the first `click`, so the timed part only clicks, sleeps,
captures, and reads. Every step records `utc`, `t_start_ms`, `t_end_ms`, and `status` from one
stopwatch; the whole result is printed as the single JSON object and also written to
`<output-dir>/sequence-result.json`. Coordinates are physical screen pixels (per-monitor DPI aware).

Evidence safety:

- `capture.name` must be one ASCII basename matching `^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`, must not be
  a Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`), and must be
  unique within the step list case-insensitively. Violations are `usage_error` before any window,
  input, or file-system work.
- `--output-dir` must not exist; it is created per invocation. PNGs and `sequence-result.json` are
  written with `CreateNew`, so existing evidence is never replaced; `files` lists only frames that
  were actually written.
- The first failing step stops the run (no later click). The result carries `category`, `error`,
  `failure_stage` (`initialization`, `step`, `save-png`, `result-json`, `cleanup`, `run`),
  `failed_step_index`, and `failed_step_op`; frames captured before the failure are still saved.
- The UIA root is resolved after the output directory is created. If that fails (`null` root:
  `target_error`; exception: `target_error` when the window is gone, otherwise `tool_error`), no
  step runs and the run is saved as `failure_stage: initialization` with empty `steps`/`files`. `result_json_persisted`
  says whether `sequence-result.json` was written; if not, `success` is false.
- A locked desktop or non-foreground target is `environment_blocker`; a missing window or element
  is `target_error`; capture, save, and unexpected failures are `tool_error`.

## UIA vs. real input

Use a UIA pattern command (`invoke`, `get-value`, `set-value`, `set-focus`, `wait-for`) whenever it tests the
intended behavior -- it works headless and needs no foreground. Use real input (`point-click`,
`drag`, `send-keys`) only when the behavior itself requires it: self-drawn controls, pointer
routing, drag/drop, splitters, right-click/context requests, or keyboard routing. Real-input
commands bring their target to the foreground themselves as part of delivering input (and fail
fast, classified `environment_blocker`, if they can't) -- do not call `focus-window` first as a
matter of course; it uses a plain `SetForegroundWindow`, which is subject to Windows' anti-focus-
stealing restriction when called from a non-interactive/background process and was observed to
reliably report `BLOCKED` in exactly that situation even against a healthy target window.

## Host-context requirement

Real GUI verification (`launch` targeting a live app, any real-input command, `capture-window`)
must run outside any sandbox, as a normal non-elevated user, on an unlocked interactive desktop --
see [`docs/agents/winui3.md`](../../docs/agents/winui3.md) and
[`docs/agents/winui3-e2e.md`](../../docs/agents/winui3-e2e.md).

## Exact HWND targeting

Once a window's HWND is known (from `launch` or `list-windows`), address it with `--hwnd`, not
`--pid` -- a process can own more than one top-level window, and HWND is stable across title/tab
changes. Custom/self-drawn coordinates for `point-click`/`drag` must be recomputed from a fresh
`list-windows`/`search` result immediately before the action -- never reused across a move,
resize, or window-topology change.

## Popup/overlay screenshots

`capture-window` defaults to `winapp ui screenshot`'s own window-owned (WGC) capture path, which
does not include popups, flyouts, tooltips, or other overlays outside the target window's own
paint. Pass `--capture-screen` for those. On at least one host in this repository's own testing,
the default WGC path returned a blank/near-empty PNG while `--capture-screen` captured correctly --
if a capture looks suspiciously small or blank, try `--capture-screen` before assuming the target
state is wrong.

## Tests

```powershell
pwsh -NoProfile -File .\tests\driver-contract.ps1
```

Deterministic adapter-contract tests against `tests\fake-winapp.ps1` (`ELWINDUI_WINAPP_PATH`
override) -- no real `winapp`, no real GUI process. Run this before live GUI testing.
`tests\live-middle-click.ps1` is the separate host-context self-test for the middle-click
exception (see "Middle `point-click`").

Durable product E2E scenarios are owned by [`tests/e2e/`](../../tests/e2e/README.md) and consume
this driver. Do not add product-specific E2E scenarios to `tools/windows-ui-driver/tests/`; that
directory holds only this driver's own deterministic adapter-contract tests.

## No-vendoring rule

`winapp` is external, Microsoft-maintained, and versioned independently of this repository. Do not
check its executable into this repository and do not have this driver install or update it as a
side effect of running -- see the design doc's Section 10 for why the external tool's own `doctor`
version output, not a pinned binary, is this driver's reproducibility anchor.
