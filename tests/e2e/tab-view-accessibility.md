# TabView tabs in the accessibility tree

Durable product E2E case for Issue [#449](https://github.com/puchinya/elwindui/issues/449): assistive
technology finds the tabs of a native `TabView`, knows the shown one, and selects a tab. The expected
results are backend-neutral. AppKit and WinUI 3 are both required.

| Meaning | AppKit | WinUI 3 (UIA) |
|---|---|---|
| tab list | `AXTabGroup` | `Tab` |
| tab | `AXRadioButton`, subrole `AXTabButton` | `TabItem` |
| shown tab | `AXValue` is 1 | `SelectionItem.IsSelected` |
| select | `AXPress` | `SelectionItem.Select` |

## Fixture

`examples/controls-demo`: the window's own tabs, and on `Tab Order` a second `TabView` with `Page 1` and
`Page 2`.

## Rows

Every row records PASS / FAIL / NOT RUN / BLOCKED with a window capture. No row clicks a coordinate that
did not come from the accessibility tree.

- **TA-01 tabs.** PASS: the window has one tab list with every tab shown in the window, in order, and
  exactly one of them is the shown tab. Their bounds are not empty, lie inside the tab list and follow each
  other from left to right. The shown page's elements follow the tabs under the same list.
- **TA-02 select.** Select `Tab Order` through accessibility. PASS: the page changes, `Tab Order` is the
  shown tab, and the page has a second tab list with exactly `Page 1` (shown) and `Page 2`.
- **TA-02b shortened tabs.** With the window so narrow that the titles are shortened, click the center of
  the reported bounds of every window tab in turn. PASS: each click shows exactly that tab. Return to
  `Tab Order`.
- **TA-03 place.** Click the center of the reported bounds of `Page 2` with the pointer. PASS: `Page 2` is
  the shown tab, and `T4` is in the tree while `T1` is not.
- **TA-04 nested select.** Select `Page 1` through accessibility. PASS: `T1` is in the tree again.
- **TA-05 focus.** Click the text box `T1`, then select `Page 2` through accessibility. PASS: the inner tab
  list is the focused element.

Terminate the demo after the last row.
