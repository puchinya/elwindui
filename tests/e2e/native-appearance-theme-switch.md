# Native appearance follows a Theme switch

Issue [#370](https://github.com/puchinya/elwindui/issues/370) durable product E2E case for the
`appearance` Environment key (`docs/specs/theme_environment_spec.md` §6a). A Theme that sets
`appearance` must switch the native light/dark appearance, so native control visual states
(PointerOver, Pressed) stay readable after the switch, including on the button that triggered it.

Required backend: WinUI3. AppKit can consume the same semantics; its pending verification is
recorded on [#316](https://github.com/puchinya/elwindui/issues/316).

## Fixture and scope

Use `examples/docking-demo` on the final candidate HEAD. It starts with `DarkDockingTheme`
(`appearance: Dark`); the toolbar opened by **Tools** has native Buttons **Light theme**
(`VisualStudioTheme`, `appearance: Light`) and **Dark theme**, plus **System appearance** (clears
`appearance` on the application environment), **Menu target** (native context menu) and **Popup
target** (custom windowed popup). Every toolbar Button sets `foreground: theme_foreground`.

Use `tools/windows-ui-driver/windows-ui-driver.ps1` and the tester procedure in
[`docs/agents/winui3-e2e.md`](../../docs/agents/winui3-e2e.md), in host context. Store evidence in
`.agent-state/issues/<issue>/e2e/<head-short>/<run-id>/`.

All theme switches use a real `point-click` at the button's current UIA bounds center, and the
pointer is left on the button (no move afterwards). UIA invoke is not an acceptance action.

## NAT-01 — Light switch, clicked button under the pointer

1. Launch, open **Tools** (UIA invoke is allowed for this setup step), wait 1.5 s.
2. Real-click **Light theme**; wait 1.5 s; capture the window.

PASS requires, in the capture, the toolbar to be light and the **Light theme** label to be drawn in
dark text that is clearly distinguishable from the button background (it is in the PointerOver
state), and the other toolbar labels to be dark too. A white or near-background label on the
clicked button is FAIL.

## NAT-02 — Dark switch, clicked button under the pointer

Continue the same process: real-click **Dark theme**; wait 1.5 s; capture.

PASS requires a dark toolbar and the **Dark theme** label in light text clearly distinguishable from
its background, with the other toolbar labels light too.

## NAT-03 — Pressed state after a switch

Continue: real-click **Light theme** again so the light appearance is active. Then start a
`drag --from <center> --to <center> --hold-ms 2000` on **Dark theme** as a background process,
wait 700 ms, capture the window while the button is held, and wait for the drag to finish.

PASS requires the held **Dark theme** label to be readable (dark text on the light appearance's
pressed background) in the mid-hold capture. If the capture cannot be taken while the press is
held, classify NOT RUN with the reason.

## NAT-05 — an already-open floating window follows both directions

The **Solution Explorer** item hosts a native TextBox (**Search**), whose default native
background shows the native appearance.

1. Start from Dark (relaunch or click **Dark theme**). Real-drag the **Solution Explorer** tab
   header to a point outside the main window and on the same monitor, so exactly one floating
   window appears (the tear-out of `docking-native-parity.md` DNP-06). Capture the floating window.
2. Without closing or re-creating it, real-click **Light theme** in the main window; capture both
   windows.
3. Real-click **Dark theme**; capture both windows.

PASS requires the floating window's Search TextBox to be light after step 2 and dark after step 3,
matching the main window, with the same floating HWND throughout.

## NAT-06 — context menu and custom popup opened after a switch

For each direction (first **Light theme**, then **Dark theme**), after the real-click switch:

1. Real right-click **Menu target**; capture the native menu; dismiss it by left-clicking an empty area of the document surface.
2. Real right-click **Popup target**; capture the popup (it hosts **Popup button**, a native Button
   with the default appearance); dismiss it the same way. Escape does not dismiss these surfaces with the driver's `send-keys`, and a switch click on an unclosed surface is consumed by its light dismiss.

PASS requires the menu surface and **Popup button** to be light after the Light switch and dark
after the Dark switch.

An already-open custom popup is light-dismissed by the click that switches the theme, so a switch
while it stays open cannot be produced with real input; record that sub-case as NOT RUN with this
reason.

## NAT-07 — System restores the OS appearance

Record the OS app mode (`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`
`AppsUseLightTheme`, read only). From Light, real-click **System appearance**; capture.

PASS requires the native controls to match the OS app mode, not the previously forced Light. Judge
by the colors the native toolkit draws itself: the **Popup button** label, the clicked toolbar
button's PointerOver label, and the Search TextBox border and placeholder. With OS dark these are
light (white or light gray). Fluent dark control fills are translucent, so their surfaces still look
light over the unchanged light ElwindUI Theme colors; a light surface alone is not a failure. The
other OS mode requires changing an OS setting and is NOT RUN unless the owner switches it for the
run.

## NAT-08 — unthemed app follows a live OS app-mode change

Fixture: `examples/notepad` (no Theme; a `CustomTabView` with a native editor in each tab). This
row changes an OS setting and runs only with the owner's approval. Record
`AppsUseLightTheme` first, and restore it afterwards. Change only `AppsUseLightTheme`, followed by
a `WM_SETTINGCHANGE` `ImmersiveColorSet` broadcast.

1. With the OS app mode dark, launch notepad; capture.
2. While it runs, set the app mode light; wait 2 s; capture.
3. Set the app mode dark again; wait 2 s; capture.

PASS requires, after each switch and without a restart:
- the native editor to follow the OS mode;
- the tab strip chrome (the selected and unselected tab backgrounds, the content frame and the add
  button) to switch with it;
- the tab header text and the close and add glyphs to stay readable against their backgrounds.

## NAT-09 — System follows a live OS app-mode change (themed app)

Fixture: docking-demo. Owner approval and restoration apply as in NAT-08. Click
**System appearance**, then switch the OS app mode light and back to dark, capturing after each
switch. PASS requires the native controls (the **Popup button** label in a popup opened after the
switch, and the floating Search box, if one is open) to follow the OS mode. The Theme-authored
colors stay as authored.

## NAT-04 — unthemed default is unchanged

Covered by unit tests rather than GUI input: `Appearance::System` maps to
`ElementTheme::Default`, and no Theme in an unthemed app writes `appearance`. Report N/A here.

## Reporting and cleanup

Report each row as exactly PASS, FAIL, NOT RUN, or BLOCKED, with HEAD, PID/HWND, click
coordinates, capture paths, and the visual observation that supports the verdict. Terminate the
process with the driver's `terminate` command.
