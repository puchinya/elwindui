# Class Model & `#[class]` Macro Guidelines

Guidelines for AI agents working with `elwindui-macros` (`#[elwindui_macros::class]`) or hand-written runtime class hierarchies in `elwindui-core` and backend crates.

## Specification Source of Truth

- **Authoritative spec**: [`docs/specs/macro_class_spec.md`](../specs/macro_class_spec.md).
- **Internal design**: [`docs/design/tools/class_macro_design.md`](../design/tools/class_macro_design.md).
- If source or design conflicts with `macro_class_spec.md`, do not change the spec without an approved contract change.

## Class Hierarchy Convention

- Use bare struct names with no suffix. `#[class]` generates the matching `{Name}Ext` trait, the `base`
  storage for `inherits = Parent`, and forwarding for every ancestor trait. Do not hand-write that
  delegation; if it is missing or wrong, fix the macro.
- Declare `construct` as the only source of constructor inputs. The macro generates the public `new`;
  do not add a competing `new` or build instances from struct literals (`macro_class_spec.md` §6).
- Verify every `#[class]` change with `rust-analyzer diagnostics .` in addition to `cargo check`.

## Overrides and removed class modes

- `#[overridable]`/`#[overrides]` work at any descendant depth and across crates. Do not add a
  type-specific workaround (inherent-method shadowing, UFCS, a second override system).
  `Window::show`/`hide`/`close` (`crates/elwindui-core/src/ui/controls/window.rs`) is the reference
  example.
- The `trait_only`, `struct_only`, `abi_props`, and `no_ancestor_forward` modes were removed by Issue
  #313 and are rejected by name. Do not reintroduce an interface/implementor split for a native
  control: declare it once in Core as a class-backed component and put the OS widget behind a backend
  peer ([`native_peer_design.md`](../design/runtime/native_peer_design.md)).

## Ancestor resolution

`class_macro_design.md` describes these mechanisms. When changing them, keep these invariants:

- Ancestor traits resolve through the per-class `__ElwindUIOwnExt` alias. Do not add a
  `{ConcreteName}Ext` compatibility alias; if resolution looks broken, fix it at the macro level.
- Whether to reattach generic arguments to an ancestor's `Ext` trait depends on that ancestor's shape.
  Never decide it from `same_crate_classes` or another same-crate registry, which is empty for classes
  from another crate, and never append or drop the arguments unconditionally. Use the existing
  per-ancestor mechanisms: `__ElwindUIOwnExtBound_<name>` for supertrait bounds and
  `__elwindui_apply_own_ext_<name>` for dispatch routing.
- The same rule applies at every recursive hop, not only the immediate `inherits` edge. Keep
  `AncestorRoute` metadata unresolved until a real descendant chain reaches that hop.
- A root class's `as_ui_element(&self) -> &Self` stays pinned to the root's concrete type. Do not
  change it to return `&dyn RootExt`. Cross-crate reference fixture:
  `crates/elwindui/tests/class_chain_cross_crate.rs`.

## `Window` lifecycle hooks

[`component_lifecycle_design.md`](../design/runtime/component_lifecycle_design.md) §4i and §4j own the
full design. When changing this code, keep these invariants:

- `mount_override`/`unmount_override` are framework-reserved. DSL authors use only
  `on_mount`/`on_unmount`, and `mount()`/`unmount()` themselves are not overridable.
- The two hooks are deliberately asymmetric:

  ```text
  mount_override:   self.base.mount_override(..) first, THEN install the close-request handler
  unmount_override: clear the close-request handler FIRST, then self.base.unmount_override()
  ```

- The close-request handler captures only a `Weak`. Its result means the same on every backend:
  `true` vetoes the native close because the framework is handling it; `false` lets the native close
  proceed because the owner is gone. Never cancel the native close unconditionally.
- Keep the native close decision in a pure, unit-tested function (`should_allow_native_close` on
  AppKit, `decide_native_close`/`should_veto_native_close` on WinUI 3); a real native window cannot be
  built in a `#[test]`.
- `Window::construct()` passes `__self_weak` (`Weak<dyn WindowExt>`) to
  `NativePeerFactory::create_window`. For a generated component that inherits `Window`, it points at
  the outer component, never a separate inner `Rc<Window>`. The backend's `retain_window` makes it
  strong on first `show()`. This is separate from the close-request handler's `Weak`; do not merge them.
