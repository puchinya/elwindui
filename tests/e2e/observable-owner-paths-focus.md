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
  `Toggle mounted`, then `Rename owners` and `Report`.
- Section 1 rows, each a native `TextBox` (TwoWay) next to a `TextBlock` (OneWay): `store=`,
  `env=`, `nested=`, `iflet=`, `match=`. Initial values `store-A`, `env-A`, `current-A`,
  `selected-A`, `selected-A`. A field belongs to the row whose status line it overlaps vertically
  (`dump-tree` exposes no placeholder). `Swap owners` replaces the nested, `selected` and
  environment owners with new instances (`-B`, `-C`, ...); `Poke old owners` writes `STALE-<n>`
  into the instances the last swap (or clear) replaced; `Clear selected` sets `selected` to `None`
  (`iflet=none`, `match=none`); `Rename owners` appends `*` to the current nested, selected and
  environment owners; `Bump store` appends `+` to the store. `Toggle mounted` removes the whole
  block (`block=unmounted`) and builds a new one; the block is an inline element of the branch, so
  leaving the branch unmounts it.
- `Popup target (secondary-click)` opens a context popup reading `popup=<store>|<env>|<nested>`.
- Instrumentation (fixture-side): each of the five OneWay lines counts how often its text is
  evaluated. `Report` publishes `evals=store:<n>;env:<n>;nested:<n>;iflet:<n>;match:<n>` and
  `owners=cur:<t>;sel:<t|none>;env:<t>;pcur:<t|->;psel:<t|->;penv:<t|->` (current and previous
  owners' titles, read from the model, `-` when there is none). One model change of a path
  evaluates its line exactly once; a duplicate subscription evaluates it more often, and a stale
  one evaluates it while the block is unmounted or when only a previous owner changed.
- Section 2: native `TextBox` A (`A (native)`), self-drawn tab stop `[C]`, `Toggle hidden
  container`, and a container collapsed at start holding native `TextBox` B and self-drawn tab stop
  `[D]`. Enter in A calls `focus()` on B; the `Request focus for D` button and Enter on C call
  `focus()` on D (a native button click does not take the first responder on macOS). Status lines:
  `focused=<A|B|C|D|none>` (from got/lost focus), `last_request=<seq> <target> -> <result>`
  (`seq` counts requests from 1; `result` is what `focus()` returned, or `missing` when the
  fixture could not reach the target), `hidden=<Collapsed|Visible>`, `focus_log=` (the last eight
  got/lost events, `<seq>:+A` / `<seq>:-A`, `seq` counting every event), `targets=B:<ok|missing>,
  D:<ok|missing>` (whether B was identified as the container's text input and D as its self-drawn
  tab stop).

Buttons are exposed with their text as the AX description; read the identifier from `dump-tree`
before use. Every status line is an `AXStaticText` value. Real input means `click --via mouse` /
`point-click` and synthesized keyboard input on the foreground window; typing into a field: click
it with real input, then `type-text --identifier <field> --focus-via none` (the driver must confirm
that field holds the focus).

## Runner

`run-appkit.py` in [`observable-owner-paths-focus/`](observable-owner-paths-focus/) runs the rows
on AppKit with real input, judges them from these AX values and writes the evidence under
`.agent-state/issues/<issue>/e2e/<head>/<run-id>/`. It builds the fixture itself, refuses a dirty
worktree unless `--allow-dirty` (such a run is not acceptance evidence), and records the tested
HEAD, the binary hash, the driver hash and freshness, the doctor result, macOS and arch. A
`--rows` subset must hold a leading run of each group (OP, FR) in the order below. Every requested
row ends PASS, FAIL (the product differed from the expectation), BLOCKED (could not be judged:
precondition, driver, evidence capture) or NOT RUN (the app exited); the exit status is 0 only when
every requested row is PASS. A row is decided together with its clean-up and capture: if the app
exits after the row's last read, a stray window cannot be closed, or the capture fails or raises,
the row is not PASS. A failure outside the rows (build, driver freshness, doctor, launch, an
unexpected runner error, terminate) still gives every requested row a terminal status and writes
the evidence. `test_run_appkit.py` checks the judgements and the reporting against a
simulated fixture (`python3 -m unittest discover -s tests/e2e/observable-owner-paths-focus`).
Without the runner, use the AppKit tester procedure in
[`docs/agents/appkit-e2e.md`](../../docs/agents/appkit-e2e.md).

## Rows

Each row records its status with the AX values read before and after, and a window capture at the
end of the row; a missing capture is not PASS. A driver `success: true` alone is never PASS. The
rows run in this order and each starts from the state the previous one left: OP-01, OP-02, OP-03,
OP-04, OP-05, OP-08, OP-06, OP-07, then FR-01, FR-02, FR-02b, FR-03.

"The view matches" means: all five status lines and all section 1 fields equal the expected owner
values exactly (absent rows absent, no other field in section 1), and after `Report` the `owners=`
line equals the expected current and previous owners.

### Owner paths

- **OP-01 OneWay initial values.** PASS: the view matches the initial values; every line was
  evaluated.
- **OP-02 TwoWay from native input.** For each of the five fields in turn: click it, press
  `backspace` until it is empty, type `typed-<path>`, press `tab`. PASS: after every edit the view
  matches (the `iflet=` and `match=` rows both follow either field, as they bind the same owner; no
  other row changes) and `owners=` shows the write on the model.
- **OP-03 Model to native.** Press `Bump store`. PASS: the view matches (store field and line gain
  `+`), and only the store line was evaluated, once.
- **OP-04 Owner swap.** Press `Swap owners`. PASS: the view matches the new `-B` (or next) owners,
  `owners=` shows the replaced owners as previous, the store line was not evaluated. Then type into
  the env, nested and if-let fields: each write reaches the new owner and the previous owner keeps
  its title.
- **OP-05 Previous owner is stale.** Press `Poke old owners`. PASS: `owners=` shows `STALE-<n>` on
  all three previous owners, the view still matches (no line or field changes), and no line was
  evaluated.
- **OP-08 Deferred popup.** Secondary-click `Popup target`. PASS: the popup shows exactly
  `popup=<store>|<env>|<nested>` of the current owners. The popup is its own key window, so a real
  click outside it light-dismisses it: with the popup open, trigger `Bump store` with
  `click --via ax-press` (a model-change stimulus, not evidence of native input). PASS: the popup,
  still open, shows exactly the new tuple (store with one more `+`). Still with the popup open,
  trigger `Rename owners` the same way. PASS: the same popup, still open, shows env and nested
  with one more `*` (the Environment and nested paths are live, not read once at open). Send Escape to the popup window
  (without the frontmost gate: the popup is never the main/AX-focused window). PASS: the popup
  window disappears; if it stays open the row is FAIL. Press `Swap owners` with real input, reopen:
  it shows exactly the new tuple, with env and nested different from before the swap. A window a
  row leaves open is closed before the next row; if it cannot be closed, that row is not PASS.
- **OP-06 Binding re-entry.** Click A, press `Clear selected`. PASS: the view matches
  (`iflet=none`, `match=none`, no if-let/match fields; store/env/nested lines not evaluated).
  Press `Poke old owners`. PASS: `owners=` shows `STALE-<n>` on the selected owner just cleared
  (and the other previous owners), the view still matches, and no line was evaluated (the owner
  the branch left no longer drives the view). `Rename owners` evaluates env and nested once each. Click A, press `Swap owners`. PASS: the view
  matches the new `selected-` owner with both fields present; typing into the restored if-let and
  match fields reaches the new owner; `Rename owners` then evaluates env, nested, iflet and match
  exactly once each (no duplicate subscription after re-entry).
- **OP-07 Unmount and remount.** Click A, press `Toggle mounted`. PASS: `block=unmounted`, none of
  the five lines or fields. While unmounted press `Bump store`, `Rename owners`, `Swap owners`.
  PASS: `owners=` shows the changes and no line was evaluated (the unmounted block holds no live
  subscription). Click A, press `Toggle mounted`. PASS: the view matches the current owners;
  typing into the restored nested field reaches the owner; `Rename owners` evaluates env, nested,
  iflet and match exactly once each; `Bump store` then makes the view match (store field and line
  gain `+`) and evaluates the store line exactly once (no duplicate subscription after remount).

### Refused focus requests (R9)

Every request is judged as a fresh one: `last_request` must carry the next `seq` (so an earlier
request with the same outcome cannot be mistaken for it) and `targets=B:ok,D:ok` must hold (a
`missing` target is never a refusal). A refusal leaves `focused`, the AX focus and `focus_log`
unchanged (no new event); an acceptance adds exactly the lost/got pair.

- **FR-01 Native target.** Click A. Precondition: `focused=A`, A is the AX focused element. Press
  `enter`. PASS: next `seq`, `B -> false`, `focused=A`, A still the only AX focused field, no new
  focus event, and typing `x` appends exactly `x` to A's value.
- **FR-02 Self-drawn target.** Press `tab` from A until `focused=C`. Precondition: no native field
  is AX focused. Press `enter`. PASS: next `seq`, `D -> false`, `focused=C`, no new focus event, no
  native field AX focused.
- **FR-02b Self-drawn target from a native focus.** With the container still collapsed, click A,
  press `Request focus for D`. PASS: next `seq`, `D -> false`, `focused=A`, A still the only AX
  focused field, no new focus event.
- **FR-03 Targets become focusable.** Press `Toggle hidden container` (`hidden=Visible`). Click A,
  press `enter`. PASS: next `seq`, `B -> true`, `focused=B`, new events exactly `-A` and `+B`, and
  B (the field below A) is the only AX focused field. Click A, press `Request focus for D`. PASS:
  next `seq`, `D -> true`, `focused=D`, new events exactly `-A` and `+D`, and no native field is AX
  focused. (Tab order across native and self-drawn stops is not part of this case.)

## Cleanup

Terminate the demo with the driver's `terminate` (no force under normal conditions).
