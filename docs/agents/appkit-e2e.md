# AppKit Native E2E

macOS-specific rules for native E2E. Read [`e2e.md`](e2e.md) first: it owns tester routing, the
instruction sheet, retry limits, result classification, and evidence.

In Codex, use the `elwindui-appkit-e2e-tester` skill for the tester so that its role is visible.

## Driver binary

Swift source is the development authority. The checked-in binary is the permission-stable artifact
that all ordinary GUI verification uses:

```zsh
ROOT="$(git rev-parse --show-toplevel)"
BIN="$ROOT/tools/macos-ui-driver/bin/macos-ui-driver"
"$ROOT/tools/macos-ui-driver/verify-e2e-binary.sh"   # freshness check
"$BIN" doctor
```

`doctor` must report `success:true`, `accessibility:true`, and `screen_recording:true`; otherwise
native E2E is BLOCKED.

Rebuild only when `Package.swift` or `Sources/**/*.swift` changes, the binary is missing or corrupt,
or the user explicitly requests driver remediation. After replacing it, preserve mode `100755`,
update [`bin/PROVENANCE.md`](../../tools/macos-ui-driver/bin/PROVENANCE.md), rerun the freshness
check, and run `doctor` outside the sandbox. If the TCC permission is lost, native E2E is BLOCKED
until it is re-established. Never use a refresh sidecar for unrelated work.

## Sandbox and permissions

Run every `macos-ui-driver` command outside the sandbox. Codex's workspace-write sandbox does not
expose the macOS Accessibility and Screen Recording grants, even when the same binary succeeds from
Terminal. Request elevation per command; do not switch the global profile to full access.

## Foreground and action grouping

| Commands | Foreground |
|---|---|
| `find`, `dump-tree`, `set-focus`, `wait-for`, `click --via ax-press`, `capture-window` | not required, unless foreground behavior is the subject of the case |
| `click --via mouse` (the default), `point-click`, `drag`, `resize`, keyboard input that depends on the frontmost application | required |

Each driver invocation is a separate process, and the agent's window may regain foreground between
them. Run `focus-window` immediately before each foreground-sensitive action, in the same
host-context shell invocation. If focus fails, do not run the action:

```zsh
run_focused() {
  local target="$1" focus_stdout="$2" focus_stderr="$3" action_stdout="$4" action_stderr="$5"
  shift 5
  "$BIN" focus-window --pid "$PID" --window-id "$target" --timeout 5 \
    >"$focus_stdout" 2>"$focus_stderr" || return
  "$BIN" "$@" >"$action_stdout" 2>"$action_stderr"
}
```

For a cross-window drag, focus the source window immediately before the drag. Run `capture-window`
directly after resolving the current window ID.

## Custom surfaces

Docking headers, tab strips, compass targets, and other custom surfaces may be absent from the
Accessibility tree. Use coordinate commands for them, after `focus-window` has succeeded:

```zsh
"$BIN" point-click --pid <pid> --window-id <id> --x <screen-x> --y <screen-y> [--button left|right]
"$BIN" drag --pid <pid> --window-id <id> \
  --start-x <screen-x> --start-y <screen-y> --end-x <screen-x> --end-y <screen-y> \
  [--button left|right] [--steps <n>] [--duration <seconds>]
```

Both commands verify that the target window is still frontmost/main/focused and reject points
outside its AX bounds. While a long drag runs, a separate elevated `capture-window` can record the
mid-drag preview.

## Evidence

```zsh
ISSUE=<owning-issue-number>
CASE_ID=<case-id>
HEAD_SHORT="$(git rev-parse --short=12 HEAD)"
RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)"
CASE="$ROOT/.agent-state/issues/$ISSUE/e2e/$HEAD_SHORT/$RUN_ID/$CASE_ID"
mkdir -p "$CASE"
```

In addition to the shared fields, record the driver's SHA-256, its source fingerprint, and the
freshness result.

## Command illustration

```zsh
"$BIN" launch --path "$ROOT/target/debug/<example>" --wait-window-timeout 5
# Read PID once from launch's own output and reuse it for every compatible step.
"$BIN" list-windows --pid "$PID"
"$BIN" capture-window --window-id <id> --out "$CASE/window.png"
"$BIN" terminate --pid "$PID" --timeout 5
```
