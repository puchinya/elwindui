# Observable owner paths and refused focus requests on native controls

Durable product E2E case for Issue [#358](https://github.com/puchinya/elwindui/issues/358), which
verifies on a real host what [#316](https://github.com/puchinya/elwindui/issues/316) F-3 and G-4
require:

- Observable owner paths of [#138](https://github.com/puchinya/elwindui/issues/138) (store
  singleton, `#[environment]`, nested owner, `if let` binding, `match` binding) reach real native
  input controls in both directions, follow owner swaps, ignore the previous owner, stay live in a
  deferred popup, and survive unmount/remount (`docs/specs/dsl_spec.md` §5 and §9).
- A focus request to an element under a collapsed ancestor is refused without moving the current
  focus or the native first responder, for a native control and for a self-drawn tab stop
  ([#350](https://github.com/puchinya/elwindui/issues/350) R9).

The expected results are backend-neutral. AppKit execution is required for #316; WinUI 3 may reuse
the rows through its own tester procedure.

## Fixture

`examples/owner-paths-demo` (`cargo build -p owner-paths-demo`), one window:

- Section 1 buttons: `Swap owners`, `Poke old owners`, `Clear selected`, `Bump store`,
  `Toggle mounted`.
- Section 1 rows, each a native `TextBox` (TwoWay) next to a `TextBlock` (OneWay): `store=`,
  `env=`, `nested=`, `iflet=`, `match=`. Initial values `store-A`, `env-A`, `current-A`,
  `selected-A`, `selected-A`. `Swap owners` replaces the nested, `selected` and environment owners
  with new instances (`-B`, `-C`, ...); `Poke old owners` writes `STALE-<n>` into the instances the
  last swap replaced; `Clear selected` sets `selected` to `None` (`iflet=none`, `match=none`);
  `Toggle mounted` removes the whole block (`block=unmounted`) and puts it back.
- `Popup target (secondary-click)` opens a context popup reading `popup=<store>|<env>|<nested>`.
- Section 2: native `TextBox` A (`A (native)`), self-drawn tab stop `[C]`, `Toggle hidden
  container`, and a container collapsed at start holding native `TextBox` B and self-drawn tab stop
  `[D]`. Enter in A calls `focus()` on B; the `Request focus for D` button and Enter on C call
  `focus()` on D (a native button click does not take the first responder on macOS). Status lines:
  `focused=<A|B|C|D|none>` (from got/lost focus), `last_request=<target> -> <true|false>`,
  `hidden=<Collapsed|Visible>`, `focus_log=` (the last eight got/lost events, `+A`/`-A`).

Buttons are exposed with their text as the AX description; read the identifier from `dump-tree`
before use. Every status line is an `AXStaticText` value. `run-appkit.py` in [`observable-owner-paths-focus/`](observable-owner-paths-focus/) runs every row
on AppKit with real input, judges it from these AX values and writes the evidence; otherwise use the
AppKit tester procedure in
[`docs/agents/appkit-e2e.md`](../../docs/agents/appkit-e2e.md); real input means `click --via mouse`
/ `point-click` and synthesized keyboard input on the foreground window. Typing into a field: click
it with real input, then `type-text --focus-via none`.

## Rows

Each row records PASS / FAIL / NOT RUN / BLOCKED with the AX values read before and after, and a
window capture at the end of the row. A driver `success: true` alone is never PASS.

### Owner paths

- **OP-01 OneWay initial values.** Read the five status lines and five field values. PASS: they
  match the initial values above.
- **OP-02 TwoWay from native input.** For each of the five fields: click it, select all
  (`cmd+a` is not a named key; press `backspace` until empty), type `typed-<row>`, press `tab`.
  PASS: the row's status line shows the typed text; the `iflet=` and `match=` rows show the same
  text because they bind the same owner; no other row changes.
- **OP-03 Model to native.** Press `Bump store`. PASS: the store field and `store=` both gain a
  trailing `+`.
- **OP-04 Owner swap.** Press `Swap owners`. PASS: `env=`, `nested=`, `iflet=`, `match=` and their
  fields show the new `-B` (or next) values; `store=` is unchanged.
- **OP-05 Previous owner is stale.** Press `Poke old owners`. PASS: no status line or field shows
  `STALE-`.
- **OP-06 Binding re-entry.** Press `Clear selected`, then `Swap owners`. PASS: after the clear
  `iflet=none` and `match=none`; after the swap both rows show the new `selected-` value with their
  native fields present and editable (type into one, its status line follows).
- **OP-07 Unmount and remount.** Press `Toggle mounted` twice. PASS: the first press shows
  `block=unmounted` and removes the five fields; the second press restores all five rows with the
  current owners' values, and OP-02 still passes on one restored field.
- **OP-08 Deferred popup.** Secondary-click `Popup target`. PASS: the popup shows
  `popup=<store>|<env>|<nested>` with the current values. The popup is its own key window, so a
  real click outside it light-dismisses it: with the popup open, trigger `Bump store` with
  `click --via ax-press` (the model change is what is under test, not the click). PASS: the popup,
  still open, shows the new store value. Close it with Escape (focus the popup window first),
  press `Swap owners` with real input, reopen: it shows the new env/nested values.

### Refused focus requests (R9)

- **FR-01 Native target.** Click A (real input). PASS precondition: `focused=A` and A is the AX
  focused element. Press `enter`. PASS: `last_request=B -> false`, `focused=A`, A is still the AX
  focused element (native first responder unchanged), and typing `x` goes into A.
- **FR-02 Self-drawn target.** Press `tab` from A until `focused=C`. Press `enter`. PASS:
  `last_request=D -> false` and `focused=C`.
- **FR-02b Self-drawn target from a native focus.** With the container still collapsed, click A,
  press `Request focus for D`. PASS: `last_request=D -> false`, `focused=A`, A is still the AX focused element.
- **FR-03 Targets become focusable.** Press `Toggle hidden container` (`hidden=Visible`). Click A,
  press `enter`. PASS: `last_request=B -> true`, `focused=B`, B is the AX focused element. Click A,
  press `Request focus for D`. PASS: `last_request=D -> true`, `focused=D` (`focus_log` ends with
  `-A +D` in either order), and no native field is the AX focused element. (Tab order across native and self-drawn stops is not part of this case.)

## Cleanup

Terminate the demo with the driver's `terminate` (no force under normal conditions).
