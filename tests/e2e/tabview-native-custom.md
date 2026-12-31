# Native TabView / CustomTabView

Durable product E2E case for the Native / Custom TabView split of Issue
[#334](https://github.com/puchinya/elwindui/issues/334) and the CustomTabView palette of
[#347](https://github.com/puchinya/elwindui/issues/347). Windows execution is owned by
[#350](https://github.com/puchinya/elwindui/issues/350). The expected results are backend-neutral
unless a row says otherwise; AppKit may reuse the rows (the WinUI 3 `Ctrl+F4` accelerator row has
no AppKit counterpart).

Native TabView is page switching only: no add button, no close button, no drag or reorder, and no
close accelerator. Add and close are CustomTabView requests that the host decides on.

## Fixtures

| Fixture | Used by |
|---|---|
| `examples/controls-demo`, main window `TabView` (one tab per area) | TV-01..TV-05 |
| `examples/controls-demo`, popup-host section "6. Tab removal" (tabs `Tab L1`..`Tab L6`, `Remove first tab`, `Remove selected tab`) | TV-06 |
| `examples/controls-demo`, popup-host section "0. Clip probe" (first on the tab) | CL-01 |
| `examples/custom-controls-demo`, `CustomTabView` (Overview / Inspector / Activity, add button, status line) | CT-01..CT-05 |
| `examples/notepad`, documents in a `CustomTabView` | NP-01..NP-03, CT-05, CT-06 |
| `examples/docking-demo`, dock groups rendered by `CustomTabView` | CT-03, DK-01 |

Use `tools/windows-ui-driver/windows-ui-driver.ps1` and the tester procedure in
[`docs/agents/winui3-e2e.md`](../../docs/agents/winui3-e2e.md). Coordinates are window-relative and
recomputed from a fresh `list-windows`/`search` before every real-input action. Tooltips and flyouts
are captured with `capture-window --capture-screen`.

On AppKit, [`tabview-native-custom/run-appkit.py`](tabview-native-custom/run-appkit.py) runs CT-05
(custom-controls-demo and notepad), NP-01..NP-03 and CT-06 with real input through
`macos-ui-driver`, judging them from the AX tree (tabs are `AXRadioButton`/`AXTabButton`, Issue
#359). Its `G-AX` row covers the AX part of #316 G: only the selected document's editor is exposed,
and it keeps its Core logical identifier across switches. `CT-05-paint` measures notepad
paint-over in window captures: with empty document 2 selected, no pixel of its editor area differs
in color from the empty editor NP-01 captures before any other document exists (a caret strip at
the left edge is left out), so a uniform surface over the whole area counts too; with document 1
selected the same area shows its text. It judges color differences in that editor area only. NP-02 and NP-03 also require that only the selected document's editor is
exposed after each close. What a PASS does not cover is reported as `NOT RUN` on every run:
paint-over on custom-controls-demo pages (judge the per-selection images by eye), clicks on those
pages (they hold no clickable content), and the native part of G-2 (NSView identity, `setHidden`,
detach, caret/scroll, first-responder move). That native part is checked separately, outside this
runner, by `collapsed_page_hides_its_native_editor_in_place` in the AppKit main-thread regression
(`cargo run -p elwindui-backend-appkit --features native-peer-regression --example
native_peer_runtime`); this runner still reports `G-2-native` as `NOT RUN`. The runner builds both
fixtures, refuses a dirty worktree, and exits 0 only when every requested row passed with its
image. `python3 -m unittest discover -s tests/e2e/tabview-native-custom` checks its judgements
against simulated apps.

## Rows

Every row records PASS / FAIL / NOT RUN / BLOCKED with a screenshot and the named UIA/status
evidence. A driver `success: true` alone is never PASS.

### Native TabView (controls-demo)

- **TV-01 no add/close affordance.** Capture the main window. PASS: the tab strip shows no `+`
  button and no per-tab close (`×`) button, on the selected tab, on a non-selected tab and while
  hovering a tab. UIA `search` under the TabView finds no add or close button.
- **TV-02 selection by real input.** Click a non-selected tab header (real input), then another.
  PASS: each time the page content changes to the chosen tab, the previously selected page's
  elements are no longer in the UIA tree, and the newly selected page's elements are (#332). The tabs
  themselves are exposed as well (#449); selecting them through accessibility is covered by
  [`tab-view-accessibility.md`](tab-view-accessibility.md), so this row uses real input only.
- **TV-03 `Ctrl+F4` does nothing.** With a tab selected and keyboard focus inside the TabView,
  `send-keys --via send-input` `Ctrl+F4`. PASS: the tab count and selected tab are unchanged and the
  window stays open. No `Ctrl+F4` accelerator tooltip is shown over the tab content (#304), also
  after opening and closing a context menu on the tab content.
- **TV-04 middle click does nothing** (Windows: the driver's bounded middle-click exception,
  [#353](https://github.com/puchinya/elwindui/issues/353)). `point-click --button middle` on a non-selected and on the
  selected tab header. PASS: tab count and order unchanged.
- **TV-05 drag does nothing.** Drag a tab header horizontally past its neighbour and release, then
  drag one vertically out of the strip. PASS: tab order unchanged, no new window, no drag visual
  left behind.

### Native TabView mutation (controls-demo popup-host section)

- **TV-06 insert/remove/selection consistency.** Select `Tab L3`, press `Remove selected tab`, then
  `Remove first tab`. PASS: after each press the tab count drops by one, exactly one tab is
  selected, its page content is shown and is the only page in the UIA tree. With a tab's popup
  open, a primary click only light-dismisses the popup (the press is consumed, as in
  [`context-menu-popup-surface.md`](context-menu-popup-surface.md) CMP-32); click the button again
  to remove the tab.

### Clip (controls-demo popup-host section 0)

- **CL-01 a partly clipped native control takes input only where visible.** On the `Popup Hosts`
  tab, section 0 shows the top 20 px of the 40 px `Clip probe button` above the line
  `Clip probe clicks: N`. Real-click the button 10 px below its top edge, then 30 px below its top
  edge (over the counter line, inside the button's clipped half). PASS: the first click shows
  `Clip probe clicks: 1`, the second leaves it at 1, and nothing of the button paints below the
  20 px line.

### CustomTabView (custom-controls-demo)

- **CT-01 add button UIA.** UIA `search` the CustomTabView add button. PASS: it is exposed as
  control type `Button` with a non-empty name; `invoke` on it makes the status line read
  `Add requested · the host appended "New 1" ...` and a `New 1` tab appears and is selectable.
- **CT-02 close request is advisory.** Click a tab's close button (real input). PASS: the status
  line reads `Close requested for tab <index> ...` and the tab is still present.
- **CT-03 hidden add button is not exposed.** In `examples/docking-demo`, whose document/tool
  groups are CustomTabViews with `show_add_button` off, PASS: no add button is visible in any group
  and UIA `search` for an add button in the window finds none.
- **CT-04 palette and layout (#349).** Capture the CustomTabView in the default Windows appearance.
  PASS: the demo's light theme foreground selects the dark tab palette on its dark backdrop, and the
  tab strip, selected/unselected tabs, close glyphs and page text are legible and unclipped. Notepad
  and docking-demo CustomTabViews keep their existing palette. Chrome at the platform default
  foreground follows a live system appearance switch on both backends (#370); that is checked by
  [`native-appearance-theme-switch.md`](native-appearance-theme-switch.md), not here.
- **CT-05 non-selected pages stay hidden.** In notepad with two documents holding different text,
  and in custom-controls-demo, PASS: only the selected page's content (text, native editors, status
  lines) is visible; nothing of a non-selected page paints over it or receives clicks, and after
  switching tabs and typing, the text goes to the selected document only.
- **CT-06 a hidden page cannot keep or regain focus (#350).** In notepad with two documents holding
  different text: click into document 1's editor, select document 2 by clicking its header, then
  press Tab and Shift+Tab several times and type a marker after each. Select document 1 again.
  PASS: no marker ever appears in document 1; document 1 still holds its original text and caret
  editing works after clicking into it (the editor was kept, not recreated).

### Notepad

- **NP-01 edit and add.** Type text into the first document, add a document. PASS: two tabs, the
  new one selected and empty, the first one still holds its text after selecting it again.
- **NP-02 close non-selected and selected.** With three documents and the middle one selected,
  close the first, then close the selected one. PASS: closing the first keeps the same document
  selected; closing the selected one selects the document now at its index or the new last one.
- **NP-03 last document is kept.** Close the only remaining document. PASS: it stays open and
  selected, the window stays open.

### Docking

- **DK-01 existing docking operations.** Run the docking rows of
  [`docking-native-parity.md`](docking-native-parity.md) that use tab groups (select, close, drag
  out, re-dock). PASS: they behave as that case expects; this row only guards against a regression
  from the TabView change.

## Cleanup

`terminate --pid <pid> --timeout 5` for every launched demo, recording whether force was needed.
