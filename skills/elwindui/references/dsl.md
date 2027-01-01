# Components, bindings, and `view!`

## Contents

- [Field kinds](#field-kinds)
- [View models and stores](#view-models-and-stores)
- [Bindings](#bindings)
- [Event handlers](#event-handlers)
- [Control flow](#control-flow)
- [Composition: body or template](#composition-body-or-template)
- [Inheritance and overrides](#inheritance-and-overrides)
- [Lifecycle hooks](#lifecycle-hooks)
- [Creating components from Rust](#creating-components-from-rust)

## Field kinds

| Attribute | Use | Set by |
|---|---|---|
| `#[param]` / `#[param(default = expr)]` | fixed when created; required without a default | caller, once |
| `#[prop]` / `#[prop(default = expr)]` (the default kind) | value that may change | caller, any time |
| `#[state(default = expr)]` | private view state | the component itself |
| `#[computed(expr = expr)]` | read-only value derived from other fields | nobody |
| `#[bindable]` | a view model, as `std::rc::Rc<ViewModel>` | caller, once |
| `#[environment(name)]` | value inherited from the UI tree | an ancestor or theme |

Use `#[prop]`, not `#[param]`, for anything displayed that can change: a `#[param]` keeps its first value.

A component with a `body` or `template` needs a base after `inherits`. Common bases are `Window`,
`VerticalLayout`, `HorizontalLayout`, `Grid`, `Control`, `ContentControl`, and `TrayIcon`.

```rust
#[elwindui::component(inherits HorizontalLayout)]
struct TodoRow {
    #[bindable]
    item: std::rc::Rc<TodoItem>,
    #[state(default = false)]
    editing: bool,

    body: view! {
        spacing: 8.0
        ToggleSwitch { is_on <=> item.done }
        if editing {
            TextBox { text <=> item.title, width: 200.0 }
        } else {
            TextBlock { text: item.title }
        }
        Button { text: "Edit", on_click: || { editing = !editing; } }
    }
}

#[elwindui::component]
impl TodoRow {}
```

The body sets the base's own properties directly (`spacing: 8.0`). Do not wrap the content in another
`HorizontalLayout { .. }`. Attributes are separated by commas or newlines.

## View models and stores

```rust
#[elwindui::viewmodel]
mod todo_view_model {
    pub struct TodoViewModel {
        #[observable(default = Vec::new())]
        items: Vec<TodoItem>,
        #[observable(default = String::new())]
        draft: String,
        #[computed(expr = !draft.trim().is_empty())]
        can_add: bool,
        #[computed(expr = items.len() as i32)]
        count: i32,
    }

    impl TodoViewModel {
        fn add(&self) {
            let item = TodoItem::new();
            item.set_title(draft.clone());
            items.push(item);
            draft = String::new();
        }
    }
}
```

- From outside, use generated methods: `vm.draft()`, `vm.set_draft(value)`, `vm.add()`.
- Every `fn` and `async fn` in the `impl` is an action.
- `Vec<OtherViewModel>` is a list of shared items: the getter returns `Rc` elements, and rows keep their
  identity. `items.push(item)` and `items.remove(index)` update the UI.
- For a `Vec` of plain values, assign a new vector instead of calling `push`:

  ```rust
  let mut next = names.clone();
  next.push(name);
  names = next;
  ```

- Use `#[elwindui::store]` instead of `#[elwindui::viewmodel]` for one app-wide instance, and read it as
  `SettingsStore::instance().font_size`. The syntax inside is the same.
- `#[async_computed(expr = fetch(query))]` runs an `async fn` that returns `Result<T, E>` whenever its
  inputs change. The getter returns `AsyncComputed<T>`: `Loading`, `Ready(T)`, or `Failed(String)`.
- Put `#[elwindui::dsl_enum]` on an enum used in `match`. It also gives `Mode::values()`, to list every
  member with `for mode in Mode::values()`, and `mode.label()`. Set the label with `#[label("..")]` or
  `#[label(t!("key"))]` on a member; the default is the name.
- Put `#[elwindui::dsl_struct]` on a plain struct whose fields a `for` row reads (`item.title`).
- A function may return a value, and `count += 1` works in it.
- Constrain a field with `#[range(0..=100)]`, `#[step(5)]` (with a range), or `#[length(1..=16)]` on a
  `String`. A later assignment that breaks it is ignored with a warning; a first value that breaks it
  panics, and a literal is a compile error.

## Bindings

| Syntax | Meaning |
|---|---|
| `text: vm.title` | one-way: updates when `vm.title` changes |
| `text <=> vm.title` | two-way: also writes user input back |
| `text: once!(expr)` | evaluated once |
| `text: format!("{} items", vm.count)` | one-way with formatting |

Operators, `as`, and `if`/`match` expressions work in a value: `spacing: gap * 2.0`,
`text: if busy { "..." } else { "OK" }`. For other calls, use `#[computed]`.

The value may be a field of the component, or a path from a `#[bindable]` field, a store, an
`#[environment]` field, an `if let`/`match` binding, or a `for` item. Paths can be nested
(`vm.document.title`). Use `?` for an optional step: `vm.document?.title.unwrap_or_default()`.

`<=>` needs a writable target: `#[prop]`, `#[state]`, or `#[observable]`. It does not accept `#[computed]`
fields or paths that contain `?`; unwrap with `if let` first.

## Event handlers

```rust
on_click: vm.add                                  // action without arguments
on_click: || { editing = !editing; }              // block
on_select: |index| vm.select(index)               // one argument
on_select: |index| { vm.log(index); vm.select(index); } // several statements
```

A block body is plain Rust: call getters and actions with `()`, as in `vm.title()`. Closure parameters are
plain names without types.

Do not write `Rc<dyn Fn(..)>` for a callback field. Declare `on_pick: fn(usize)`.

## Control flow

```rust
for item in vm.items {
    TodoRow { item: item }
}

if vm.is_admin {
    Button { text: "Manage" }
} else {
    TextBlock { text: "Read only" }
}

if let Some(current) = vm.selected {
    TextBlock { text: current.title }
}

match vm.state {
    LoadState::Idle => { TextBlock { text: "Ready" } }
    LoadState::Loading => { TextBlock { text: "Loading…" } }
    LoadState::Failed => { TextBlock { text: "Import failed", foreground: "#c0392b" } }
}
```

- A condition may compare and combine fields and paths (`count > 0 && !busy`). Move other calls to a
  `#[computed]` field.
- For code that differs by OS, use `cfg!(target_os = "macos")`. `elwindui::env::locale()` and
  `env::direction()` are defaults for a `#[param]`.
- `if let` works on `Option<Rc<T>>`. `match` arms may bind one field: `State::Loaded(doc) => ..`.
- A `for` body may contain `if`, `match`, `if let`, and another `for`, but no `let` element.
- `for` keeps rows only when the items are `Rc`, including lists of view models. For other types, changing
  the list rebuilds every row.
- `for` needs a parent that holds a list. `Window`, `ScrollView`, and `ContentControl` hold one child, so
  put a layout inside them.

## Composition: body or template

- Layout and `Window` components use `body: view! { .. }`.
- Components based on `Control` or `ContentControl` draw themselves with `template: template_view!(..)`.
  They may add a `body` that only sets their own properties and events, such as `tab_stop` or `on_tapped`.

```rust
#[elwindui::component(inherits ContentControl)]
struct Badge {
    label: String,

    template: template_view!(|badge: Self| {
        Grid {
            Rectangle { fill: "#3a3a3c", corner_radius: 8.0 }
            TextBlock { text: badge.label, foreground: "#ffffff", margin: 4.0 }
        }
    }),
}

#[elwindui::component]
impl Badge {}
```

A template is private to accessibility. When the inner text and controls are the real content, use a
`body` on a layout instead. To show the caller's child inside a template, place one `ContentPresenter {}`
in it.

## Inheritance and overrides

Write a built-in base by its bare name and a user-defined base by its full path from `crate`.

```rust
// src/panels/panel.rs
#[elwindui::component(inherits VerticalLayout)]
struct Panel {
    #[prop(default = String::from("panel"))]
    heading: String,

    body: view! {
        TextBlock { text: heading }
    }
}

#[elwindui::component]
impl Panel {
    #[overridable]
    fn label(&self) -> String {
        "panel".to_string()
    }
}

// src/panels/loud_panel.rs
#[elwindui::component(inherits crate::panels::Panel)]
struct LoudPanel {
    body: view! {
        TextBlock { text: format!("{heading}!") }
    }
}

#[elwindui::component]
impl LoudPanel {
    #[overrides]
    fn label(&self) -> String {
        format!("{}!", base::label())
    }
}
```

`panels/mod.rs` must re-export the base with a glob, `pub use panel::*;`; `main.rs` needs no re-export.
The derived body adds its children after the base's. Inside the component `impl`, each method must be
`#[overridable]` or `#[overrides]`; put other methods in a separate plain `impl` block.

Controls such as `Button` cannot be inherited. Compose them instead.

## Lifecycle hooks

Write hooks at the start of the body:

```rust
body: view! {
    on_mount: { println!("mounted"); }
    on_unmount: { println!("unmounted"); }
    on_update(heading): { println!("heading changed"); }

    TextBlock { text: heading }
}
```

A base's hooks run by themselves; do not call `base::on_mount()`.

## Creating components from Rust

Use `elwindui::new!(Card(title: "Sales".to_string(), value: 12000))`. Arguments are always named.
`#[param]` and `#[bindable]` fields without a default are required. Import the extension trait to call
inherited methods, for example `use elwindui::ui::WindowExt;` for `show`, `hide`, `close`, and `set_title`.

To reach one element from Rust, name it at the start of the body, place it in the tree, and call the
generated accessor:

```rust
body: view! {
    #[id("status")]
    let status = TextBlock { text: "Ready" };

    Button { text: "Save", on_click: vm.save }
    status
}

// elsewhere, with `use elwindui::ui::TextBlockExt;`
view.status().set_text("Saved");
```
