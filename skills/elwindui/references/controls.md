# Controls

Built-in elements need no import inside `view!`. "Two-way" properties accept `<=>`. Enum types come from
three modules:

| Module | Types | Import for `view!` |
|---|---|---|
| `elwindui::ui` | `ButtonRole`, `CheckState`, `TextAlignment`, `SurfaceBackdrop`, `ContextMenuPresentation` | not needed |
| `elwindui::core::layout` | `GridLength`, `HorizontalAlignment`, `VerticalAlignment`, `Visibility` | needed |
| `elwindui::core::graphics` | `TextWrapping`, `Stretch`, `FontWeight`, `Color`, `Brush`, `IconSource`, `SystemIcon` | needed |

Other Rust code must import all of them.

## Properties of every element

- Size: `width`, `height`, `min_width`, `max_width`, `min_height`, `max_height`, `margin`
- Placement: `horizontal_alignment` (`Left`, `Center`, `Right`, `Stretch`), `vertical_alignment` (`Top`,
  `Center`, `Bottom`, `Stretch`), `visibility` (`Visible`, `Collapsed`)
- Focus: `tab_stop`, `focus_order`
- Accessibility: `accessibility_label`, `accessibility_role`, `accessibility_hint`,
  `accessibility_identifier`
- Context: `context_menu`, `context_popup`
- Events: `on_tapped`, `on_double_tapped`, `on_key_down`, `on_key_up`, `on_got_focus`, `on_lost_focus`,
  `on_pointer_pressed`, `on_pointer_moved`, `on_pointer_released`, `on_pointer_entered`,
  `on_pointer_exited`, `on_pointer_wheel_changed`

`margin` is one number for all four sides. Native controls also accept `background`, `foreground`,
`tooltip`, `font_family`, `font_size`, `font_weight`, and `font_style`. Colors can be literals such as
`"#c0392b"`.

## Layout

| Element | Properties |
|---|---|
| `VerticalLayout`, `HorizontalLayout` | `spacing`, `background` |
| `Grid` | `rows`, `columns`, `row_spacing`, `column_spacing`, `background`; children set `Grid::row` and `Grid::column` |
| `ScrollView` | one child; `vertical_scroll_enabled`, `horizontal_scroll_enabled` |

```rust
use elwindui::core::layout::GridLength;

content: Grid {
    rows: [GridLength::Auto, GridLength::Star(1.0)]
    columns: [GridLength::Star(1.0)]

    TextBox { Grid::row: 0, text <=> vm.draft }
    ScrollView {
        Grid::row: 1
        VerticalLayout {
            for item in vm.items {
                TodoRow { item: item }
            }
        }
    }
}
```

`Auto` fits the content, `Fixed(n)` is a fixed size, and `Star(n)` shares the remaining space. Children in
the same cell overlap in order. There is no column or row span.

## Display

| Element | Properties |
|---|---|
| `TextBlock` | `text`, `text_alignment`, `text_wrapping` (default `NoWrap`), font properties, `foreground` |
| `Image` | `source`, `stretch` (`None`, `Fill`, `Uniform`, `UniformToFill`) |
| `Rectangle`, `Ellipse` | `fill`, `stroke`, `stroke_width`; `Rectangle` also has `corner_radius` |
| `IconSourceElement` | `icon_source`, `foreground` |

If you set a fixed background color, also set `foreground`; the default text color follows light and dark
mode.

## Input

| Element | Two-way property | Other properties | Event |
|---|---|---|---|
| `Button` | | `text`, `enabled`, `role` (`Normal`, `Primary`, `Destructive`), `is_default` | `on_click` |
| `TextBox` | `text` | `placeholder`, `read_only`, `max_length`, `text_alignment` | |
| `TextArea` | `text` | | |
| `PasswordBox` | `password` | `placeholder`, `max_length`, `reveal_enabled` | |
| `CheckBox` | `checked` (`CheckState`) | `text`, `enabled` | |
| `RadioButton` | `checked` (`bool`) | `text`, `group`, `enabled` | |
| `ToggleSwitch` | `is_on` | `enabled` | |
| `Slider` | `value` (`f32`) | `min`, `max`, `step`, `enabled` | |
| `Dropdown` | `selected_index` (`usize`) | children: `DropdownItem { text: ".." }` | |

Use the two-way property for input values. `CheckState` is `Unchecked`, `Checked`, or `Indeterminate`.
`ToggleSwitch` has no label; put a `TextBlock` next to it.

## Tabs

```rust
TabView {
    selected_index <=> vm.active_tab
    TabViewItem { header: "One", TextBlock { text: "1" } }
    TabViewItem { header: "Two", TextBlock { text: "2" } }
}
```

`TabView` only switches pages. For tabs that users add and close, use `CustomTabView`.

## `elwindui-custom-controls`

A separate crate in the same repository:

```toml
elwindui-custom-controls = { git = "https://github.com/puchinya/elwindui" }
```

Write its elements with the crate path:

```rust
elwindui_custom_controls::CustomTabView {
    show_add_button: true
    for doc in vm.documents {
        elwindui_custom_controls::CustomTabViewItem {
            header: doc.file_name
            DocumentView { doc: doc }
        }
    }
    selected_index <=> vm.active_tab
    on_add_request: vm.new_tab
    on_close_request: |index| vm.close_tab(index)
}
```

`CustomTabView` only *requests* changes; the view model adds or removes the document.

`CustomListView` builds only the visible rows, so use it for long lists. Its `selected_index` is an
`Option<usize>`:

```rust
elwindui_custom_controls::CustomListView {
    selected_index <=> selected
    for name in names {
        TextBlock { text: name }
    }
}
```

Rows are destroyed when they scroll away, so keep row state in the item. `CustomGridSplitter` resizes
`Grid` tracks. Docking layouts are in the `elwindui-docking` crate; read `docs/specs/docking_spec.md`.

## Window

`title`, `width`, `height`, `left`, `top`, `menu_bar`, `content`, `backdrop` (`SurfaceBackdrop`), and
`always_on_top`. Size and position are initial values only. The view is built on the first `show()`.
`hide()` keeps state; `close()` ends the window.
