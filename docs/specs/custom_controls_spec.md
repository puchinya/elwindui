# Custom controls specification

This document is the normative public contract for the reusable controls in
`elwindui-custom-controls`. It is a prerequisite for Docking; it does not define
Docking layout or persistence.

## Authoring and inheritance

The controls are ordinary authored components:

```rust
#[elwindui::component(inherits Control)]
pub struct CustomTabView { /* ... */ }

#[elwindui::component(inherits ContentControl)]
pub struct CustomTabViewItem { /* ... */ }

#[elwindui::component(inherits Control)]
pub struct CustomGridSplitter { /* ... */ }

#[elwindui::component(inherits Control)]
pub struct CustomListView { /* ... */ }
```

They use the existing `#[component]` and `template_view!` composition
mechanisms. Their appearance is authored as a default template subtree made
from ordinary visual primitives; the template frontend shares the ordinary
`view!` grammar. They do not introduce new `#[class]` controls, native
TabView/SplitView wrappers, or backend-native public types, and these controls
do not emit chrome directly from a `render()` override. `CustomListView` is the exception: its
private row and scrollbar elements paint their own surface, so that a row costs one element besides
its content.

The generated class shape of a composed custom control carries its own public
`#[prop]` and `#[content]` metadata across crate boundaries. Consequently,
ordinary `view!` callers can use a custom control's typed properties and bare
children declaratively; computed/state fields remain implementation details and
are not exposed as writable construction properties.

## CustomTabView

`CustomTabView` owns an ordered typed `#[content(children)] children` list of
`Rc<CustomTabViewItem>`. Its public properties are:

- `selected_index: usize`, default `0`, TwoWay;
- `tab_strip_position: TabStripPosition`, default `Top`;
- `tab_width_mode: TabWidthMode`, default `Equal` (WinUI `TabViewWidthMode`):
  `Equal` gives every header the same width; `SizeToContent` keeps each header's
  content width; `Compact` is `SizeToContent` where an unselected header shows only
  its icon (its title collapses, as WinUI's `Compact` visual state) and the selected
  header shows its title. The connected presentation keeps titles in `Compact`, as
  WinUI.Dock's TabViewItem template has no Compact state;
- `close_button_presentation: CloseButtonPresentation`, default `Always`;
- `show_add_button: bool`, default `false`;
- `add_button_label: String`, default `"Add tab"`: the add button's accessible name. The
  library has no translations of its own, so applications pass localized text.

Its declarative request callbacks are `on_add_request: fn()` and
`on_close_request: fn(usize)`. The programmatic equivalents are
`set_on_add_request(Box<dyn Fn()>)` and the existing `set_on_close_request` /
`set_on_close_requested`; each pair shares one callback slot.

The ordered-list surface is `children(&self) -> &dyn
ListExt<dyn CustomTabViewItemExt>`, with the established `ListExt` mutation
operations. `set_children(Vec<Rc<CustomTabViewItem>>)` is the concrete
replacement convenience API used by authored and programmatic callers.

The source setter stores a changed `selected_index` without invoking the
write-back callback. Equal assignments are no-ops. A valid user selection stores
the new index and invokes `set_on_selected_index_change` exactly once; selecting
the already selected item is a no-op. An out-of-range source value is preserved
and means that no item has selected content. Child list mutations do not rewrite
the numeric selection or invoke the TwoWay callback.

`set_on_close_request` is advisory. A request for an item whose `closable` value
is `false` is rejected. `CloseButtonPresentation::Never` hides the pointer
affordance; it does not disable an application-issued close notification.
Accepted requests emit one `TabCloseRequestedEventArgs`/index notification;
the control never removes a child automatically.

`show_add_button = true` shows an add button after the last tab header. It is
an independent template element, not a tab: it has no index, never changes the
selection or the child list, is not a drag source, and is excluded from tab
insertion positions. One completed primary click on it (press and release
inside the button) emits one `on_add_request`; the application decides whether
and what to add. The default presentation uses a 32×24 logical-pixel button
(24×24 in Docking's connected presentation) placed 4 logical pixels after the
last header and vertically centered in the strip, drawn with a vector plus glyph
and the same hover/pressed backgrounds as the close button. Its width and gap
are reserved before the remaining strip width is distributed among the headers;
when hidden it reserves nothing. It is shown with zero items. A Bottom view with
exactly one item keeps its strip when the add button is shown.

While shown, the add button is exposed to accessibility as a Button named by
`add_button_label` that advertises Activate, as public content of the
`CustomTabView` rather than private template chrome; one Activate emits one
`on_add_request` with the same no-implicit-change rule. A hidden add button is
not exposed.

Each item is exposed to accessibility as a `Tab` named by its `header`, with `selected` set for
the selected item; Activate or Select on a tab selects it through the user-selection path, so
`on_selected_index_change` is notified once when the selection changes. A shown close slot is
exposed as a Button child of its tab, named "Close <header>" so each tab's close button is
identifiable by name, and renamed when the header changes; one Activate emits one
`on_close_request` for that index and never edits the list. Only the selected page's content is
exposed; unselected pages are not, because their wrappers are collapsed. Tabs, their close
buttons, the add button and the selected page are public content of the `CustomTabView`, not
private template chrome.

Tab drag callbacks use `TabDragStartedEventArgs`, `TabDragMovedEventArgs`, and
`TabDragCompletedEventArgs`. Each carries the current child index, root-relative
position, and optional normalized logical-desktop `screen_position`; completion
also carries `canceled`. A left header press becomes a drag at 4 logical pixels.
The press below that threshold emits no drag callbacks. Core cancellation emits
one canceled completion and item removal cancels an active drag before detach.

The default presentation follows standard WinUI 3 TabView: a 40 logical-pixel
strip includes an 8-pixel outer inset and a 32-pixel item header; the first header
also starts 8 pixels after the leading edge. Normal headers share the strip
equally within a 100–240-pixel range (the native `TabViewItemMinWidth` /
`TabViewItemMaxWidth`) and resolve to whole logical pixels. Headers are never
reduced below that range or their compact content width. When they are wider
than the strip, the strip scrolls horizontally like the native TabView: a
scroll-backward and a scroll-forward button (32 pixels each, accessible names
"Scroll tab list backward" / "Scroll tab list forward") appear at the leading
and trailing edges only while the strip overflows. Each click or wheel step
moves the headers by 50 pixels within the scrollable range, the backward button
is disabled at the start and the forward button at the end, and the selected
header is brought fully into view when the selection or the strip width
changes. Headers scrolled under the buttons are clipped. The add button stays
after the visible tab area. The selected outline's lower feet extend 4 pixels beyond
each logical header edge, as in the native TabView.
Titles use 12-pixel type and selected titles are semibold. Closable headers use
8/4-pixel leading/trailing insets and a 32×24 close-button slot. Selected outlines
join the content edge; hover and pressed actions use subtle backgrounds. Colors
remain legible under platform light and dark themes.

Docking uses a framework-internal connected presentation, preserving its
WinUI.Dock decoration. In that presentation, `TabStripPosition::Top` reserves
a 32 logical-pixel strip above content;
`Bottom` reserves it below, except that a Bottom view with exactly one item
collapses the strip to zero height. Both positions use the same strip and
header height regardless of `tab_width_mode`. Selected content occupies the remaining rectangle;
unselected items stay attached (each page in a private page wrapper) with their state and native controls kept, and the wrapper is `Visibility::Collapsed`, so an unselected page takes no part in layout, rendering, hit testing, focus or accessibility. The presenter never writes the page content's own visibility or clip.
Header widths reserve the same close slot for `Always` and `OnPointerOver`, so
hover does not resize a tab. Compact width measurement includes the title,
leading/trailing insets, icon, and reserved action slot. A measured compact tab
must retain enough width to show its title rather than collapsing to icon-only
or action-only chrome.

The connected strip baseline uses a six-logical-pixel leading rule and continues to the
right of the compact tab headers. Header text follows the WinUI.Dock header
insets: 12 logical pixels at the leading edge and 8 at the trailing edge. The
selected header has a one-pixel rounded top outline whose lower edge meets the
selected-content frame; its seam is filled by the frame color. Bottom position
mirrors the strip/header relationship while retaining upright text.

The selected header joins the selected-content frame with the corresponding
rounded outline treatment. Unselected headers retain their separator and
bottom-line structure; pointer-over presents the tab-header hover background
without changing selection. These visual states do not replace wrappers or page
content.

In the connected presentation, `Equal` distributes available tab-strip width among the current items,
with each header capped at 200 logical pixels. `SizeToContent` and `Compact` measure each
header from its content, capped at 200 logical pixels; long titles therefore do
not take the entire strip. Like WinUI.Dock's `TabView` template, the connected
strip never reduces headers and never scrolls: headers wider than the strip
extend past it and are clipped at the tab view's edge. Compact mode changes width
behavior only, not strip height, header height, selection, or content
arrangement.

The default template is a `Grid` containing a private non-rendering tab-strip
presenter and a private non-rendering content presenter. The strip uses the
existing `HorizontalLayout` semantics. A private strip host places the leading
rule, compact tab headers, and trailing baseline in that order. Top places the
strip in row 0 and Bottom places it in row 1; the other row is the
selected-content presenter and its rounded frame.

## CustomTabViewItem

`CustomTabViewItem` inherits `ContentControl` and exposes:

- `header: String`, default `""`;
- `icon: Option<elwindui::core::graphics::IconSource>`, default `None`;
- `closable: bool`, default `true`;
- inherited `content` as the single logical content element.

The item’s authored default template subtree is the tab header: it contains a
`TextBlock`, an optional `IconSourceElement`, a fixed close slot, and a
selected-frame slot. The inherited `content` is not rendered by
the header. A private content presenter owns the visual presentation of all
current item contents while preserving each item as the logical owner;
selection only changes arrangement and never reparents content.
The default item uses a `32`-pixel header with no separate indicator track.
In Docking's connected presentation, the item header tracks are `30` logical pixels for the header and `2` for the
indicator at `Top`, and `2` for the indicator followed by `30` for the header at
`Bottom`; the total item height remains `32` for both compact and non-compact
presentation.

The default close affordance is a private composed component using a 32×24-pixel
slot preceded by a 4-pixel gap and a vector close glyph; connected chrome uses
a 24×24-pixel slot matching WinUI.Dock's 6-pixel action padding and 12-pixel icon box.
`Always` and `OnPointerOver` reserve the same
slot width; `Never` removes the slot. Close press/release is handled by that
private visual through Core routed input and implicit capture.

Equal `header` and `closable` assignments are no-ops. Metadata updates refresh
the owning tab through a private weak callback. `IconSource` values are realized
only by Core's `IconSourceElement`; user images are not recolored and no
SystemIcon geometry is copied into this crate.

## CustomGridSplitter

`CustomGridSplitter` inherits `Control`, declares no child collection, and is a
backend-neutral composed control. Its public properties are
`resize_direction: GridResizeDirection` (default `Auto`),
`resize_behavior: GridResizeBehavior` (default `BasedOnAlignment`),
`parent_level: usize` (default `0`), `drag_increment: f32` (default `1.0`),
and `keyboard_increment: f32` (default `8.0`). There is no orientation
property or compatibility alias.

At the beginning of each transaction the splitter resolves and freezes the
target visual ancestor, its parent Grid, the attached row/column index, the
affected pair, the active direction, the exact track definitions, resolved
track sizes, and effective track constraints. `Auto` chooses columns when
horizontal alignment is not `Stretch`, rows when vertical alignment is not
`Stretch`, then columns when arranged width is no greater than height, and
rows otherwise. `BasedOnAlignment` maps the non-stretch edge to the adjacent
pair and centered/stretch alignment to the previous-and-next pair. Invalid
ancestors, Grids, resolved sizes, or pair indices create no transaction.

The splitter owns live Grid mutation. Pointer deltas are cumulative from the
original press, truncated to the effective drag increment, clamped by both
affected tracks' Grid-owned min/max constraints, and derived from the original
track snapshot. Fixed/Auto pairs become Fixed when resized; mixed Star pairs
retain their Star side; Star/Star pairs retain Star definitions and use
baseline resolved sizes as their weight basis. Pointer cancellation restores
the exact original definitions before completion notification. A normal
completion keeps the resized definitions.

`CustomGridSplitter` is focusable. Relevant arrow keys create one atomic
keyboard transaction using the same resolution, constraint, and mutation engine;
keyboard positions are `None`, and keyboard input is ignored while a pointer
transaction is active. Invalid increments fall back to `1.0` and `8.0`.

The public notifications are `GridSplitterResizeStartedEventArgs`,
`GridSplitterResizeDeltaEventArgs`, and `GridSplitterResizeCompletedEventArgs`,
with `set_on_resize_started`, `set_on_resize_delta`, and
`set_on_resize_completed`. Notifications identify direction, target/sibling
indices, input kind, optional positions, and the effective cumulative delta.
Grid mutation or rollback, session update/clear, and then notification are the
required ordering. The default template is ordinary composed chrome with a
centered 24-by-4 logical-pixel grip for `Rows` and a 4-by-24 grip for `Columns`.
The grip stays inside the parent-assigned splitter hit target. Docking creates a
12-logical-pixel inter-pane gap with `Grid.column_spacing` or `Grid.row_spacing`
and places the 12-pixel hit target in that gap by translating the splitter from
the following pane track. This does not add a separate splitter track. `Auto`
uses a centered six-by-six grip until an explicit direction is selected. The presentation follows
the WinUI 3 CommunityToolkit Sizers `GridSplitter`: at rest the surface is transparent and the grip
uses the control strong fill with a 2-pixel radius; pointer-over fills the whole hit target with the
subtle secondary fill and pressed/dragging with the subtle tertiary fill, each with a 4-pixel
corner radius, while the grip stays visible in the control strong fill. Colors use the Fluent light
and dark values of those roles. The control does not draw chrome through a `RenderContext` override.

## CustomListView

`CustomListView` is a vertically scrolling list that builds only the rows it shows (Issue #416).

```rust
CustomListView {
    selected_index <=> vm.selected
    TextBlock { text: "Plugins" }
    for plugin in vm.plugins {
        PluginRow { name: plugin.name }
    }
}
```

| Item | Type, default | Contract |
|---|---|---|
| bare children | `for` regions and other elements, mixed | One element is one row. A row's index counts every row, fixed ones included |
| `item_height` | `Option<f32>`, `None` | `None` sizes each row to its content; `Some` fixes every row's height |
| `show_separators` | `bool`, `true` | A separator line between rows |
| `selection_mode` | `ListSelectionMode` (`None` / `Single`), `Single` | |
| `selected_index` | `Option<usize>`, `None` | TwoWay |
| `on_item_click` | `fn(usize)` | A row was tapped, or Enter was pressed on the current row |
| `on_selection_changed` | `fn(Option<usize>)` | The control changed the selection |
| `scroll_to_index(usize)` | method | Scrolls as little as possible to show the whole row; past the end means the last row |

### Rows

- Only the visible rows and four rows on each side exist. A `for` item's row that leaves that range
  is unmounted and discarded together with its subscriptions, and built again when it comes back:
  state kept only inside a row is lost, so keep it in the item.
- A fixed element (anything not produced by `for`) belongs to the application. Out of range it is
  only taken out of the tree, and it is unmounted with the list or with its `if`/`match` branch.
- A `for` body with several elements makes one row of each; they are built and discarded together.
- Row heights are measured when a row is built. The heights of rows not built yet are estimated from
  the measured ones, so the scrollbar settles as the list is scrolled.
- With an unconstrained height the list asks for its first ten rows (fewer if it has fewer) and
  scrolls inside that height; it never builds every row.
- Transition modifiers on a `for` body have no effect here: rows also come and go by scrolling.

### Selection and items

- Assigning `selected_index` shows the selection and calls no callback. When the control changes the
  selection it writes the TwoWay source and calls `on_selection_changed`, once per actual change.
- When the items of a `Vec<Rc<T>>` `for` are reordered, filtered or replaced, the selection, the
  current row and the scroll position follow the same `Rc`. If the selected item is gone the
  selection becomes `None`. Both are reported like a user change. An assignment made together with
  the new items wins.
- Items without `Rc` have no identity: the selected number stays, and shows nothing while it is out
  of range.
- `ListSelectionMode::None` never changes `selected_index`, also when items move or disappear;
  clicks are still reported.

### Input

- The list is one tab stop, whatever its rows contain. Row content can take focus from a press or
  from code; Tab then leaves the list, and Shift+Tab goes to the list itself.
- Up/Down, Page Up/Down and Home/End move the current row, scroll it into view and select it; Space
  selects it; Enter reports a click. A tap selects, then reports a click. When the selection
  callback changed the items, the click reports the same item's current row, or nothing if the item
  is gone. Items without identity keep their number.
- The accessibility actions of a row, `Select` (selects without a click) and `Activate` (as a tap),
  follow the row's item too when the items changed since the last layout. They fail, and report
  nothing for that row, when the item is gone.
- A pressed row that leaves the list (removed or scrolled away) is canceled with its press.
- The focus rectangle is drawn on the current row after keyboard focus or keyboard use only.
- A wheel event is handled only when it scrolled the list, so an enclosing scroll view takes over at
  either end.
- The scrollbar shows only while the rows overflow. Its thumb drags and its track pages; neither
  selects a row.

### Appearance

Hover, pressed and selected surfaces, the accent bar and the focus rectangle use the WinUI
`ListViewItem` look in light and dark, chosen the same way as the `CustomTabView` palette. The accent
and separator come from the `accent` and `separator` styles.

## Ownership and input

Each content element has one Visual owner. Reconciliation detaches old tab items
before attaching replacements and rejects duplicate/already-owned items rather
than stealing them. Selection does not detach or unmount content; removal is a
detach only. Parent callbacks and routed handlers capture `Weak` references.

Pointer delivery uses Core's `PointerDispatcher` and routed events. The custom
controls do not implement native pointer capture or backend coordinate
conversion. `PointerEventArgs.position` remains root-relative and
`screen_position` is passed through unchanged.

## Scope boundary

The crate has no dependency on Docking and contains no Docking IDs, layout
models, floating windows, or persistence format. Common cancellation/capture-loss
semantics are owned by Issue #179/PR #181; these controls consume
`on_pointer_canceled`.
