# Tab traversal across nested hosts

Durable product E2E case for Issue [#342](https://github.com/puchinya/elwindui/issues/342): `Tab` and
`Shift+Tab` run through the selected page of a native `TabView` and the content of a `ScrollView` as
one order. The expected results are backend-neutral. AppKit and WinUI 3 are both required.

## Fixture

`examples/controls-demo`, tab `Tab Order`. `S0` and `S5` are self-drawn; `T1`..`T4` are text boxes.

```text
S0 -> TabView -> T1 -> T2 -> T3 -> S5 -> (outer controls) -> S0
```

`T1`, `T2`, `T3` are on `Page 1`; `T2` and `T3` are in a `ScrollView`, and `T3` starts out of view.
`T4` is on `Page 2`. The line `Focus events:` lists the four latest events, oldest first.

Preparation for every row: select `Tab Order`, then click `T1`.

## Rows

Every row records PASS / FAIL / NOT RUN / BLOCKED with a window capture taken after the last key.

- **NT-01 forward.** Press `Tab`, type `a`, press `Tab`, type `b`. PASS: `T2` contains exactly `a`, `T3`
  contains exactly `b`, and the events end with `T1 lost, T2 got, T2 lost, T3 got`.
- **NT-02 scrolled into view.** State after NT-01. PASS: the whole of `T3` is visible.
- **NT-03 out of the nested content.** Press `Tab`. PASS: the events end with `T3 lost, S5 got`.
- **NT-04 backward.** Press `Shift+Tab` three times. PASS: the events end with
  `T3 lost, T2 got, T2 lost, T1 got`, and pressing `Tab` once more shows the whole of `T2`.
- **NT-05 page switch.** Click `T1`, then select `Page 2`. PASS: the events contain `T1 lost`, then
  `TabView got`. Press `Tab` and type `c`. PASS: `T4` contains exactly `c`. Press `Tab`. PASS: the events
  end with `T4 lost, S5 got`.

No row may insert a tab character. Terminate the demo after the last row.
