# App features

## Contents

- [Menus and shortcuts](#menus-and-shortcuts)
- [Async actions and file dialogs](#async-actions-and-file-dialogs)
- [Themes and environment values](#themes-and-environment-values)
- [Tray icon](#tray-icon)
- [Translation](#translation)
- [Animation](#animation)

## Menus and shortcuts

```rust
menu_bar: MenuBar {
    MenuBarItem {
        text: "File"
        Menu {
            MenuItem { text: "Import…", shortcut: "o", on_select: vm.import }
        }
    }
}
```

`shortcut: "o"` means Cmd+O on macOS and Ctrl+O on Windows. Longer forms look like `"Cmd+Shift+S"`.
Prefer a menu item for a command that has a shortcut.

A button can have a shortcut too. It works only when the app declares the backend features in its own
`Cargo.toml`:

```rust
Button {
    text: "Add"
    #[shortcut("Ctrl+Enter")]
    on_click: vm.add
}
```

`Ctrl` becomes Cmd on macOS. `#[shortcut]` is valid only on events without arguments, such as `on_click`.

Any element can have a context menu:

```rust
use elwindui::core::graphics::{IconSource, SystemIcon};

TextBlock {
    text: "Right-click me"
    context_menu: Menu {
        MenuItem { text: "Copy", icon: Some(IconSource::System(SystemIcon::Copy)), on_select: vm.copy }
    }
}
```

`SystemIcon` has only `Add`, `Remove`, `Delete`, `Edit`, `Copy`, `Cut`, `Paste`, `Undo`, `Redo`, `Search`,
`Settings`, and `Refresh`. Use `IconSource::Image` for others.

## Async actions and file dialogs

An action may be an `async fn`. It runs on the UI thread, so it can assign fields, but it must not block.
Move slow work to `spawn_background`:

```rust
use elwindui::platform::file_dialog;

async fn import(&self) {
    let Some(path) = file_dialog::open().await else {
        return;
    };
    state = LoadState::Loading;
    let task = elwindui::core::task::spawn_background(async move {
        std::fs::read_to_string(path)
    });
    match task.await {
        Ok(Ok(text)) => {
            for line in text.lines() {
                let item = TodoItem::new();
                item.set_title(line.to_string());
                items.push(item);
            }
            state = LoadState::Idle;
        }
        _ => {
            state = LoadState::Failed;
        }
    }
}
```

- `file_dialog::open()` and `file_dialog::save()` return `Option<PathBuf>`; `None` means cancelled. They
  take no filters.
- The background future must be `Send`. View models are not, so copy the values it needs first.
- `spawn_background` needs `#[elwindui::main]` and panics in a plain test.

## Themes and environment values

An environment value is inherited down the UI tree. A theme sets several of them at once.

```rust
use elwindui::core::environment::application_environment;
use elwindui::core::graphics::{Brush, Color};
use elwindui::core::theme::{Appearance, BrushStyle, Theme};

#[elwindui::environment_key(name = layout_spacing, value = f32, default = 8.0)]
struct LayoutSpacing;

#[elwindui::theme]
struct OceanTheme {
    #[theme(value = BrushStyle::Value(Brush::Solid(Color::rgb(0, 166, 200))))]
    primary: BrushStyle,
    #[theme(value = 16.0)]
    layout_spacing: f32,
    #[theme(value = Appearance::Dark)]
    appearance: Appearance,
}

pub fn apply_ocean() {
    OceanTheme.apply(&application_environment());
}
```

- Each theme field must name an environment key. Built-in keys include `primary`, `foreground`,
  `background`, `separator`, and `appearance`.
- Use semantic colors in views: `foreground: BrushStyle::Primary`.
- Read a value with `#[environment(layout_spacing)] gap: f32`.
- Switch themes by applying another theme; open views update.
- Override a value for part of the tree:

  ```rust
  EnvironmentScope {
      layout_spacing: 2.0
      TextBlock { text: "dense" }
  }
  ```

- `appearance` forces native light or dark mode for the whole app only, not for a subtree or one window.

## Tray icon

```rust
#[elwindui::component(inherits TrayIcon)]
struct AppTray {
    body: view! {
        icon: Some(IconSource::System(SystemIcon::Settings))
        tooltip: "Todo"
        menu: Menu {
            MenuItem { text: "Quit", on_select: || elwindui::application::exit() }
        }
    }
}

#[elwindui::component]
impl AppTray {}
```

Create it in `main` with `elwindui::new!(AppTray())`, import `elwindui::ui::TrayIconExt`, and call `show()`. While a tray icon is shown, closing
every window does not end the app, so always offer a way to quit. For a tray-only app on macOS, call
`elwindui::application::set_activation_policy(elwindui::application::ActivationPolicy::Accessory)` first.

## Translation

Put [Fluent](https://projectfluent.org) messages in `strings/en.ftl` next to `Cargo.toml`:

```ftl
app-title = Todo
remaining = { $count ->
    [one] {$count} item left
   *[other] {$count} items left
}
```

Load them once at the start of `main`, then use `t!` in views:

```rust
elwindui::i18n::declare!();
```

```rust
title: t!("app-title")
Badge { label: t!("remaining", count: vm.count) }
```

A missing message key panics at run time. `declare!` currently loads only `strings/en.ftl`; tell the user
before promising runtime language switching.

## Animation

Wrap the state change to animate its effects:

```rust
use elwindui::core::ui::{Animation, Transition};
use std::time::Duration;

fn toggle_panel(&self) {
    elwindui::core::ui::with_animation(Animation::ease_in_out(Duration::from_millis(200)), || {
        show_panel = !show_panel;
    });
}
```

Give an element that appears and disappears a transition:

```rust
if vm.show_panel {
    #[transition(Transition::opacity())]
    TextBlock { text: "Panel" }
}
```
