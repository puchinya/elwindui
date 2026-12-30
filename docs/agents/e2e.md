# Native E2E Guide (all platforms)

Rules shared by every native GUI acceptance run. Read this first, then the guide for the platform
under test:

- macOS: [`appkit-e2e.md`](appkit-e2e.md)
- Windows: [`winui3-e2e.md`](winui3-e2e.md)

These guides are the operational authority until the shared runner described in
[`native_e2e_orchestration_design.md`](../design/tools/native_e2e_orchestration_design.md) is
implemented. No shared runner, batch command, or plan-cache command exists yet.

## Ownership

| Item | Owner |
|---|---|
| Durable product/application cases | [`tests/e2e/`](../../tests/e2e/README.md) |
| Driver primitives and driver self-tests | `tools/macos-ui-driver/`, `tools/windows-ui-driver/` |
| Tester procedure | this guide and the platform guides |

Do not create permanent product scenarios under a driver directory or `docs/agents/`. Command
snippets in these guides illustrate driver mechanics; they are not test cases.

## Tester routing

For every native E2E request, the main agent must assign the real GUI execution to one bounded
tester sub-agent before invoking the driver itself, using its provider's own sub-agent mechanism.
Codex and Claude Code share the same tester contract; only the model differs:

```text
Codex target:  gpt-6-luna, reasoning effort explicitly medium
Claude Code:   Claude Haiku 5.5, normal/default reasoning configuration
               (do not enable extended thinking for routine E2E execution)
```

The Luna/medium line is the required routing policy, not proof of current enforcement. The parent
agent's reasoning effort must not be inherited as the effective child effort. When the provider
exposes it, run evidence should attest the effective tester model and effort. The repository does
not currently prove explicit Codex child-effort pinning; do not describe the policy as enforced or
invent a `.codex/config.toml` setting.

This routing still applies after context compaction and when a GUI process is already running. If
no suitable sub-agent or GUI-capable execution path is available, report BLOCKED rather than
running the E2E in the main agent.

### Tester responsibilities

- Own the complete assigned case; do not delegate again.
- Do not commit, push, or change Issue/PR state unless explicitly assigned.
- Do not modify product code or the durable case definition, and do not relax or reinterpret
  acceptance criteria. Report a case defect or gap to the main agent.
- When the instruction conflicts with repository or host reality, do not invent a replacement
  command. Stop the affected case and report BLOCKED with the exact conflict.

### Main agent responsibilities

- Turn the durable case into the instruction sheet below.
- Review the source diff, evidence, and result classification before updating GitHub.
- Own failure diagnosis, architecture judgment, remediation design, and product-code changes.

## Executing a durable case

1. Select the durable case from [`tests/e2e/`](../../tests/e2e/README.md).
2. The main agent resolves it into the five-section instruction sheet.
3. The tester executes the sheet through the platform driver.
4. The tester stores evidence under the owning Issue's immutable run directory.
5. The tester reports PASS / FAIL / NOT RUN / BLOCKED for each case.

### Instruction-sheet format

Give the tester a concrete, case-scoped sheet, not a request to design a plan. Every sheet has these
sections in this order:

1. **Scope and prohibitions** -- exact cases, completion ownership, and no re-delegation, commit,
   push, or Issue/PR update.
2. **Fixed setup** -- clone-relative paths, exact driver check, `doctor` and launch commands, the
   launch wait option, the one-process reuse rule, and required permissions and host conditions.
3. **Exact actions** -- commands in execution order, fixed case-local offsets or selectors, explicit
   focus/action grouping, and placeholders only for values read from the immediately preceding
   command's output.
4. **Expected results and stop rules** -- exact JSON fields, tolerances, and the conditions for PASS,
   FAIL, NOT RUN, or BLOCKED. Do not transfer design decisions to the tester.
5. **Evidence and cleanup** -- the per-run directory, separate stdout/stderr paths, required
   screenshots and numeric values, the compact report shape, and the exact terminate command.

## Execution rules

- Run every driver invocation outside the agent sandbox, under the host-context rules in
  [`testing.md`](testing.md#verification-execution-context).
- Use one tester, one driver, one `doctor`, one launch of the already-built target, and one healthy
  process for a compatible batch of cases. Do not relaunch or capture redundant images.
- Refresh window IDs and geometry after every move, resize, restore, or topology change (floating
  window create/close, dock/undock, monitor/DPI transition).
- Use at most one controlled retry, only after restoring foreground, target identity, geometry, and
  the expected precondition. After a second abnormal result, classify it as below.
- Keep stdout and stderr separate.
- End every batch with the driver's `terminate`, even after an abnormal result, and record whether
  force was needed. The process must terminate without force under normal conditions.

## Window-relative coordinates

Custom-control points are not portable desktop-global coordinates. The durable case supplies
`case_local_x`/`case_local_y`; derive screen coordinates from the latest window query immediately
before the action:

```text
screen_x = current_window_left + case_local_x
screen_y = current_window_top  + case_local_y
```

Never reuse an origin or coordinate captured before a move, resize, topology change, focus change,
or preceding accessibility action.

## Result classification

Use only these four results:

- **PASS** -- the action was delivered and the required application postcondition or evidence was
  actually observed. A driver command's own `success: true` is not sufficient.
- **FAIL** -- the action reached the product, but the resulting product state was wrong.
- **NOT RUN** -- the case, or its required evidence, was never executed or collected. A summary
  without the required numeric, window, or image evidence is NOT RUN, never PASS.
- **BLOCKED** -- a host, tool, session, permission, security, or foreground condition prevented the
  action from exercising the product.

Report one compact table with case, status, process and window IDs, numeric evidence, and the
immutable run/log/image paths.

## Immutable evidence

Every run uses a new directory and never overwrites earlier evidence:

```text
.agent-state/issues/<issue>/e2e/<12-digit HEAD>/<UTC run id>/[<case-id>/]
```

Record `HEAD`, `origin/master`, the OS version and architecture, `doctor` output, driver identity,
the target application's SHA-256, process/window IDs, geometry, and each action's result in the run
directory. Commit only a small reviewer-facing subset, and only when the owning Issue explicitly
requires it; see [`evidence.md`](../agent-workflow/evidence.md).

Evidence becomes invalid when any of these change: the durable case or its declared dependencies;
backend or core behavior relevant to the case; the target application; or the platform driver.
Documentation-only changes and changes limited to another backend do not invalidate it unless the
case depends on them.
