---
name: elwindui
description: Build desktop apps in Rust with ElwindUI (the `elwindui` crate) - components, `view!` markup, view models, data binding, controls, menus, themes, and app startup. Use when a project depends on `elwindui`, when code contains `#[elwindui::component]`, `#[elwindui::viewmodel]`, `view!`, or `template_view!`, or when the user asks to create or change an ElwindUI app.
---

# Building apps with ElwindUI

ElwindUI is a declarative UI library for native desktop apps in Rust. A view is written in a DSL inside
ordinary Rust files; state lives in view models. This skill is for apps that *use* ElwindUI, not for
changing the library itself.

| Read | When |
|---|---|
| [references/dsl.md](references/dsl.md) | writing components, bindings, control flow, inheritance, templates |
| [references/controls.md](references/controls.md) | choosing a control or looking up its properties and events |
| [references/app-features.md](references/app-features.md) | menus, dialogs, async work, themes, tray, translation, animation |

## Platforms

| OS | Feature | State |
|---|---|---|
| macOS | `backend-appkit` | primary backend |
| Windows | `backend-winui3` | substantial, still in progress |
| Linux | `backend-gtk4` | stub only; native controls panic |

Tell the user when a request depends on an unsupported platform. A build must enable the feature of its
target OS, or it stops with a `compile_error!`. Enabling features for other systems is harmless.

On Windows, building also needs the MSVC toolchain and restored WinUI NuGet packages. Run
`tools/restore-winui3.ps1` from the ElwindUI checkout that the app depends on.

## Set up a project

```toml
[package]
name = "my-app"
version = "0.1.0"
edition = "2024"

[features]
default = ["backend-appkit", "backend-winui3"]
backend-appkit = ["elwindui/backend-appkit"]
backend-winui3 = ["elwindui/backend-winui3"]

[dependencies]
elwindui = { git = "https://github.com/puchinya/elwindui" }
```

Declare the backend features in the app itself, exactly as above. Generated `#[shortcut(..)]` code
checks the *app's* features; without them the shortcuts silently do nothing.

## Minimal app

```rust
// src/main.rs
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::ui::WindowExt;

#[elwindui::viewmodel]
mod counter_vm {
    pub struct Counter {
        #[observable(default = 0i32)]
        count: i32,
    }

    impl Counter {
        fn increment(&self) {
            count = count + 1;
        }
    }
}

#[elwindui::component(inherits Window)]
struct MainWindow {
    #[bindable]
    vm: std::rc::Rc<Counter>,

    body: view! {
        title: "Counter"
        width: 320.0
        height: 200.0
        content: VerticalLayout {
            margin: 16.0
            spacing: 8.0
            TextBlock { text: format!("Count: {}", vm.count) }
            Button { text: "Add", on_click: vm.increment }
        }
    }
}

#[elwindui::component]
impl MainWindow {}

#[elwindui::main]
fn main() {
    let vm = Counter::new();
    let window = elwindui::new!(MainWindow(vm: vm));
    window.show();
}
```

What each part does:

- The crate-level `#![allow(..)]` is required in every crate that defines components.
- `#[elwindui::viewmodel]` removes its `mod` wrapper: `Counter` is declared next to the `mod`, so refer
  to it as `Counter`, not `counter_vm::Counter`.
- Inside view model methods, fields are plain names. `count = count + 1` calls the setter and updates
  the views that read it.
- Every component needs both the `struct` and an `impl` marked `#[elwindui::component]`, even when the
  `impl` is empty.
- `#[elwindui::main]` starts the UI loop. `main` must be a plain `fn` without arguments. The app exits
  when its last window and tray icon close.

## Workflow

1. Put state and logic in view models. Keep `view!` declarative.
2. Split the UI into small components, usually one per file. Declare each `mod` *before* the modules
   that use its component, and separate `mod` lines with blank lines so that rustfmt does not sort them.
3. Test view models with ordinary `#[test]` functions; they need no window:

   ```rust
   #[test]
   fn increment_adds_one() {
       let vm = Counter::new();
       vm.increment();
       assert_eq!(vm.count(), 1);
   }
   ```

4. Run `cargo build` after each component. Fix the first error first: a mistake inside `view!` also
   produces follow-up errors such as "no `#[elwindui::component] struct ..` was expanded".
5. Run the app and look at it before saying that a visual change works.

## Common mistakes

| Symptom | Cause and fix |
|---|---|
| `no method named set_x found for struct Rc<Child>` | The child's generated trait is not in scope. Import it with the component: `use crate::ui::badge::{Badge, BadgeExt};` |
| `no PanelExt in the root` | A component that inherits a user component needs the base's trait at the crate root. Glob re-export every level: `pub use panels::*;` in `main.rs`, `pub use panel::*;` in `panels/mod.rs` |
| `cannot find value x in this scope` from `#[computed(expr = format!(..))]` | `format!` does not work in `#[computed]`. Call a function: `#[computed(expr = summary(count))]` |
| A `#[computed]` field in a view model stays at its old value | It depends on another `#[computed]` field, which does not propagate. Compute it from the `#[observable]` fields |
| `view expression ... is not statically analyzable` | A call or macro in `view!` reads no field. Move the value into a view model, prop, or `#[computed]`, or wrap it in `once!(..)` |
| `unexpected token` naming two adjacent items | A newline did not end the expression. Add a comma: `selected_index <=> Settings::instance().index,` |
| ``does not refer to an earlier `let` binding`` naming `f32` | A suffixed number such as `2.0f32` in `view!`. Write `2.0` |
| `expected Option<IconSource>, found IconSource` | Wrap it: `icon: Some(IconSource::System(SystemIcon::Copy))` |
| Shortcuts do nothing | The app does not declare the backend features (see "Set up a project") |
| `if a == b` is rejected in `view!` | Conditions take only a field or owner path. Add a `bool` `#[computed]`, or use `match` on an enum |
| A `TextArea` or list stays small | `VerticalLayout` gives children their natural height. Use a `Grid` with a `GridLength::Star(1.0)` row |

## Check the specification

This skill is a summary. The specification of the exact version the app uses is in its ElwindUI checkout.
Find it from the app's directory:

```bash
cargo metadata --format-version 1 | grep -o '"manifest_path":"[^"]*crates/elwindui/Cargo.toml"'
```

From that checkout's root, read `docs/specs/README.md` and then only the document you need. The
specifications are in Japanese. `examples/` has working apps: `notepad` (documents and tabs),
`controls-demo` (every control), `theme-demo`, `tray-demo`, and `animation-demo`. Some examples declare
their features only on the dependency; follow this skill's `Cargo.toml` instead.

When the specification and the compiler disagree, trust the compiler and tell the user.
