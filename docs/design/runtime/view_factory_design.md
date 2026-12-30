# ViewFactory: generic deferred View factory

Normative contract: [`../../specs/ui_spec.md`](../../specs/ui_spec.md) (`context_popup`)

Tracking: [#161](https://github.com/puchinya/elwindui/issues/161) (this document's own scope — the
`ViewFactory` runtime/backend foundation); declarative `context_popup: view! { .. }` DSL codegen
sugar (§3) was split out to [#162](https://github.com/puchinya/elwindui/issues/162) and is now
implemented — see `docs/design/runtime/popup_context_menu_design.md`'s "Declarative `context_popup:
view! { .. }` DSL" subsection for the lowering mechanism in full; §3/§4 below are kept as a shorter
summary from this document's own, narrower perspective.

## 1. Relationship to `ControlTemplate<C>`

`ViewFactory` and `ControlTemplate<C>` (`docs/design/runtime/control_template_design.md`) are
**separate public types** — neither an alias nor a shared public supertype of the other, and this is
deliberate, not an oversight to unify later.

`ControlTemplate<C>` carries Control-specific semantics that `ViewFactory` does not share:
the declared template-parent alias (a strongly-typed `Weak<C>`), the `ContentPresenter`/logical-content vs.
template-visual split, and template selection fixed for the owning Control's entire mount lifetime
(selected once, in `mount()`, never re-evaluated). `ViewFactory` has none of these — it exists for
content whose lifecycle is independent of any single owner's mount lifetime and may be built again on
each new demand (a popup opened a second time gets a second, unrelated `ViewFactory::build` call, not
a re-selection of the same template instance).

What the two types share is only the shape of their private storage:

```rust
struct DeferredViewFactory<C> {
    factory: Rc<dyn Fn(C) -> Option<Rc<dyn UIElementExt>>>,
}
```

(`crates/elwindui-core/src/ui/view_factory.rs`, `pub(crate)`, not exported). `ControlTemplate<C>`
wraps `DeferredViewFactory<ControlTemplateContext<C>>` and unwraps the `Option` in `__build` (its own
contract guarantees a factory always produces a root — building is infallible from a caller's
perspective, since `ControlTemplateContext<C>::control: Rc<C>` is always alive during a build).
`ViewFactory` wraps `DeferredViewFactory<ViewBuildContext>` and stays `Option`-returning end to end,
since its `ViewBuildContext::owner: Weak<dyn UIElementExt>` may have already been dropped by build
time.

## 2. `ViewFactory` / `ViewBuildContext`

```rust
pub struct ViewBuildContext {
    pub owner: Weak<dyn UIElementExt>,
    pub environment: EnvironmentContext,
}

pub struct ViewFactory {
    factory: DeferredViewFactory<ViewBuildContext>,
}

impl ViewFactory {
    pub fn new(factory: impl Fn(ViewBuildContext) -> Option<Rc<dyn UIElementExt>> + 'static) -> Self;
    pub fn build(&self, context: ViewBuildContext) -> Option<Rc<dyn UIElementExt>>;
    pub fn build_for_any_owner(
        &self,
        owner: &Weak<dyn std::any::Any>,
        environment: EnvironmentContext,
    ) -> Option<Rc<dyn UIElementExt>>;
}
```

`ViewBuildContext` carries no popup-specific field (no dismiss handle) — a popup-specific value
(`PopupDismissAction`) is threaded through the popup-scoped `EnvironmentContext` instead
(`docs/design/runtime/popup_context_menu_design.md` §6), never through `ViewBuildContext` itself, so
that `ViewFactory` stays a genuinely general primitive: today `context_popup`
(`crate::ui::element::UIElement::context_popup`) and `TrayIcon::popup`
(`crate::ui::controls::tray_icon::TrayIcon`, which is not a `UIElement` and therefore uses
`build_for_any_owner` to keep mechanical owner-liveness enforcement without breaking
`ViewBuildContext::owner`'s existing `Weak<dyn UIElementExt>` signature), and potentially in the
future lazy tab content, dialogs, sheets, or popovers.

`owner` is always `Weak`: a `ViewFactory` value is typically stored as a property of the very element
it is a deferred view *for* (e.g. `context_popup` on the element that opens the popup), so a factory
that captured its owner strongly would create an ownership cycle through that property. `build`
upgrading a dead `owner` and returning `None` (rather than panicking or falling back to some default)
is the documented, tested contract for "the owner went away between template capture and build time."

## 3. Declarative `context_popup: view! { .. }` — implemented (Issue #162)

The durable architecture for compiling `context_popup: view! { .. }` (the same `view!` grammar as an
ordinary Component body, deferred to popup-open time, reusing `view!`'s existing parser/AST/codegen
construction pipeline rather than a separate DSL) is implemented, tracked by Issue
[#162](https://github.com/puchinya/elwindui/issues/162).

The design question the original investigation (recorded on #162) identified was precise: unqualified
identifiers written inside `context_popup: view! { .. }` (e.g. `item: selected_item`, referencing the
*enclosing* Component's own field) need to resolve exactly the way any other bare name inside an
ordinary `view!` body already does — through the same `self`/`vm` accessor-rewriting mechanism
ordinary nested elements already use — rather than through a template parent's declared-alias
convention. The shipped solution lowers the
whole `view! { .. }` block, at macro-expansion time, into its own hidden `ComponentDef`/`ViewDef` — a
real, ordinary Component whose single synthetic field (`__view_owner: Weak<Owner>`) is treated exactly
like a template's weak parent for weak-owner and Environment-propagation purposes.
Because the lowered body is a genuinely ordinary Component, every existing *DSL-attribute-value*
bare-name-resolution code path in `codegen.rs` (`emit_expr`'s own `ViewExpr::Path` handling —
`on_mount`/`lets`/`if`/`match`/`for` as *structural* `view!` constructs, element/value codegen) already
handles the body's interior correctly with no new `ViewExpr`/`ClosureBody` match arms needed there.
The implicit-owner fallback that handling applies is schema-gated (PR #165 final rereview
remediation, A2 — `ImplicitOwnerDef::readable_fields`, computed once from the source Component's own
effective fields): only a bare name that is actually a real, readable field of the source Component
falls back to `__view_owner.<name>()` — an ordinary Rust name with no relation to the source Component
is never rewritten.

This does **not** extend to the *raw Rust* inside `on_mount { .. }`/`on_unmount { .. }`/`on_update { ..
}` blocks and `on_*` event-handler closure bodies — an arbitrary, unconstrained Rust statement
sequence, not DSL grammar, walked by a separate `syn::visit_mut::VisitMut` pass
(`ViewClosureRewriter`/`rewrite_view_closure_block`/`rewrite_view_closure_expr`) that already existed
for event handlers before this Issue. That pass genuinely did need generalizing (PR #165 review
remediation, A2, further tightened by PR #165 final rereview remediation, A2): it gained an
implicit-owner fallback (`ViewClosureRewriter::resolved_implicit_owner_field`, reusing the same
2-segment `owner.field` machinery `resolved_owner` already uses) so a bare name inside one of these
raw blocks that is a known-readable field of the source Component (the exact same
`ImplicitOwnerDef::readable_fields` schema the DSL-attribute-value path above consults, so both paths
agree on membership) falls back to `__view_owner` the same way a DSL attribute value's bare name
already did. An unshadowed bare name that is *not* in that schema — a module constant, `None`, a free
function call, anything unrelated to the source Component — is left as ordinary Rust, never rewritten;
an earlier revision fell back to the owner for *any* unshadowed bare name regardless of whether it was
actually a source-Component field at all, which silently miscompiled such names into bogus
`__view_owner` getter calls. Assignment to a bare name that is a known-*writable* source-Component
field (`Prop`/`State` only — `ImplicitOwnerDef::writable_fields`) is likewise routed through that
owner's own generated `set_<name>` setter (`resolved_implicit_owner_setter`), so `selected = true;`
inside a popup event closure actually mutates the enclosing Component's own state, not a no-op. Since
raw Rust (unlike `view!`'s own attribute-value grammar) can contain arbitrary nested scopes, a real
lexical scope stack (not a single flat per-block set — an earlier revision's own bug, changing source
semantics for a block combining an outer-field read with a same-named local shadow) tracks `let`/`if
let`/`while let`/`match`/`for`/nested-closure bindings, so a local binding shadows the implicit owner
— for both reads and writes — only exactly where real Rust scoping would consider it in scope. This is
still "no second popup binding engine" in the sense the original design intended — it is the *same*
rewriter every `on_click` handler already went through, generalized (twice) rather than replaced by a
parallel mechanism built specifically for `context_popup`.

The same schema also covers *source-qualified* 2-segment paths (`vm.label`, `vm.save`) and direct
bare source-field reactivity, not just the 1-segment fallback above (PR #165 post-final rereview
remediation, A8/A9): `ImplicitOwnerDef::bindable_fields` lets `emit_path_get`/`emit_setter`/
`ViewClosureRewriter` bridge a `#[bindable]` owner through `__view_owner` instead of the nonexistent
`self.vm` an earlier revision emitted, and `ImplicitOwnerDef::reactive_fields` lets the dependency
scanners (`collect_view_expr_owner_properties`/`view_expr_has_reactive_dependency`/`view_expr_
depends_on`) recognize a direct bare source field as a real dependency of the hidden Component's
existing `__view_owner` subscription — before this, such a field could read correctly at popup-open
time but never live-update while the popup stayed open. A `#[bindable]` owner referenced this way
gets its own real `ObservableExt` subscription too (bridged through `__view_owner`, since the hidden
Component has no physical field to subscribe through directly), reusing the exact same resync-method
shape a physical bind owner already gets. See `docs/design/tools/codegen_design.md` §3.35 for the
full derivation and emission detail.

Only the small amount of new surface area needed to recognize a `view! { .. }` token sequence in
`context_popup` position, extract it into the hidden pair, and emit a `ViewFactory::new(..)` factory
that constructs a fresh instance of it per popup open is genuinely new. See
`docs/design/runtime/popup_context_menu_design.md`'s "Declarative `context_popup: view! { .. }` DSL"
subsection for the full three-part mechanism (lowering / weak-owner codegen / factory emission), and
`docs/design/tools/codegen_design.md` §3.35 for the lowering pass and the raw-block rewriter's own
lexical-scope-stack mechanism.

`context_popup` may still be authored via the low-level `ViewFactory::new(|ctx| ...)` API directly
when full manual control is wanted (see `crates/elwindui/tests/context_menu_and_popup.rs` for
examples) — the declarative sugar above compiles down to exactly that API.

## 4. Two distinct contracts — do not conflate them

This document's own scope (§§1–2) and #162's scope (§3) are both delivered, but they make different
guarantees, and the difference matters enough to state explicitly rather than leave implicit:

**The `ViewFactory` runtime contract (delivered, this document)** guarantees only:

- the factory closure is invoked at deferred build/open time, not at any earlier declaration time;
- `ViewBuildContext::owner` is supplied as `Weak<dyn UIElementExt>`;
- a popup-scoped, `derive()`-d `EnvironmentContext` is supplied;
- the owner may already be gone by build time, in which case `build` returns `None` — mechanically
  enforced by `ViewFactory::build` itself (`context.owner.upgrade()?` before the factory ever runs),
  not merely documented intent a factory could still bypass by never checking `ctx.owner`.

It does **not** guarantee that a hand-written `ViewFactory::new(|ctx| ...)` closure automatically
reads the owner's *current* field/state value — `ViewFactory::new` takes arbitrary Rust code, and a
caller can just as easily capture a stale value by mistake (e.g. `move |_ctx| { /* uses `selected_item`
captured by value before this closure was even stored */ }`) as read it correctly through `ctx.owner`.
The runtime type cannot enforce an authoring discipline it has no visibility into.

**The declarative `context_popup: view! { .. }` DSL contract (§3, #162)** additionally guarantees:

- bare identifiers referencing the *enclosing* Component's own fields/state are read fresh, at
  popup-open time, not snapshotted at any earlier point;
- the generated capture of that enclosing Component is `Weak`, matching this document's own
  no-strong-cycle rule;
- bindings/subscriptions the generated popup content creates belong to that popup instance's own
  lifetime, not the enclosing Component's.

`docs/specs/ui_spec.md`'s "owner の現在値を評価する" wording describes the second (declarative)
contract's behavior specifically — not a guarantee the first (low-level `ViewFactory`) contract
enforces mechanically, since a hand-written closure can always capture a stale value by mistake as
§4's first contract already notes.

## 5. `popup_dismiss` — a framework built-in Environment key

`PopupDismissAction`/`PopupDismissActionKey` (`crates/elwindui-core/src/ui/popup/mod.rs`) are
resolvable through the ordinary `#[environment(name)]` DSL field syntax under the fixed name
`popup_dismiss`, via `component_frontend::lookup_builtin_popup_dismiss_key` — the same
"framework-owned built-in key, no `#[elwindui::environment_key]` declaration needed" resolution path
the Semantic Style Brush keys (`primary`/`secondary`/.../`link`, `theme_environment_spec.md` §7) already
use, just with a different (non-`BrushStyle`) `Value` type:

```rust
#[environment(popup_dismiss)]
dismiss: Option<elwindui::core::ui::popup::PopupDismissAction>,
```

The framework key defaults to `None` (`PopupDismissActionKey::default_value()`).
`ContextMenuService::open_custom_popup` installs `Some(..)` into the derived popup-scoped
Environment (`docs/design/runtime/popup_context_menu_design.md` §6). The framework's DSL-managed
path does not install an active dismiss action outside popup scope; low-level typed Rust
(`EnvironmentContext::set::<PopupDismissActionKey>(..)`) remains capable of explicitly overriding
the public key, per `theme_environment_spec.md` §2 — this is not an absolute "always `None` outside
popup" runtime guarantee, only what the DSL-managed popup machinery itself does. This works today,
independent of #162 — see
`crates/elwindui/tests/context_menu_and_popup.rs`'s `popup_dismiss_environment_field_*` tests for a
Component using it end to end via the low-level `ViewFactory` API (§4's first contract).

## 6. What this revision changed at the `elwindui-core`/backend layer

The popup path is built on these rules, independent of the DSL question above:

- `ViewFactory::build` enforces owner liveness itself (`context.owner.upgrade()?` before invoking the
  factory), so a factory is never called for a dead owner.
- `ContextMenuService::open_custom_popup` takes the owner element, derives a popup-scoped
  `EnvironmentContext`, installs a `PopupDismissAction` (also resolvable declaratively, §5), and returns
  `Option<Rc<dyn PopupSurfaceHandle>>`: `None` when the factory declines to build, when a dismiss
  arrives before the popup is shown, or when the backend cannot show it.
- `PopupDismissAction` holds a private `PopupDismissState` (`Building` / `Open(Weak<..>)` /
  `Dismissed`). A dismiss during `Building` (including from the content's own `on_mount`) aborts the
  show and unmounts the content. The transition out of `Building` is one mutable borrow: `Building` →
  `Open`, or `Dismissed` stays `Dismissed` and the just-created handle is closed instead of published,
  because a backend's native "show" can dispatch synchronously.
- `PopupHost::show_popup` is fallible. On failure Core unmounts the already-built content and returns
  `None`, rather than leaking a mounted-but-never-shown subtree. A backend must not return a handle
  that wraps nothing.
- Both backends' popup close paths call `unmount_subtree`. The portable, cross-backend guarantee is
  unmount-before-ElwindUI-host-tree-detach (`TreeHost::clear_tree()`) on every dismissal path. Each
  backend's *framework-initiated* close additionally unmounts before the native visibility/detach call
  it itself issues (`removeChildWindow`/`orderOut` on AppKit, `SetIsOpen(false)` on WinUI3). WinUI3 has
  one exception: its native `Popup.Closed` event fires only *after* WinUI has changed `Popup.IsOpen`,
  so `on_native_closed` (distinct from `close()`) offers only the portable ordering. See
  [`popup_context_menu_design.md`](popup_context_menu_design.md) §6/§7 for the branch-by-branch
  sequence.
- Both backends' `InnerPopupSurface` hold the content root as
  `RefCell<Option<Rc<dyn UIElementExt>>>` and take it when `close()` completes, so a
  closed-but-still-reachable `PopupSurfaceHandle` does not keep the unmounted subtree alive.
- WinUI3's `InnerPopupSurface::show` attaches `request.content` (`TreeHost::set_tree`) only after every
  fallible native setup step (coordinate conversion, `Popup::new()`, property setters, `Closed`
  registration, `SetIsOpen(true)`) has succeeded, and reports any failure as `None`. It checks
  `is_open` after `SetIsOpen(true)` and again after content attachment, to detect a synchronous native
  `Closed` event racing the open/attach sequence.
- `component_frontend::lookup_environment_key` (read) and `lookup_writable_environment_key`
  (`EnvironmentScope`/`#[elwindui::theme]`) are separate, so `popup_dismiss` is readable through
  `#[environment(popup_dismiss)]` but not writable through either DSL write path. Semantic Style Brush
  keys resolve through both; a same-crate user key named `popup_dismiss` shadows the builtin and is
  writable. The normative contract is `docs/specs/dsl_spec.md` §4/§13 (rules 34–36) and
  `docs/specs/theme_environment_spec.md` §2.

Regression coverage: `elwindui-core`'s popup unit tests and
`crates/elwindui/tests/context_menu_and_popup.rs`.
