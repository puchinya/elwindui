# Theme and Environment implementation design

Related specification: [`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md).

Theme and Environment are separate concerns (`theme_environment_spec.md` §2, §9, §39 and Issue #84/#96), but since #96 Theme is defined *in terms of* Environment — a Theme's only job is to call `EnvironmentContext::set` (see `## Theme`) — rather than owning any runtime state of its own. This document keeps their internals in separate sections because they have different responsibilities, not because they share no type. `docs/agents/codegen.md`/`class-model.md` invariants apply to both.

## Theme

Issue #96 replaced the token/variant model this section used to describe (`ThemeToken`/`ThemeValue`/`ThemeHandle`/`ThemeFactory`/`ThemeController`/`ThemeContext`/`SystemTheme`/`#[elwindui::theme_definition]`, and each backend's pull-based native-control default-appearance resolution) with the Preset-over-Environment model below. There is no migration/compatibility path — the old types no longer exist in `crates/elwindui-core/src/theme.rs`.

### Theme is a Preset, not a runtime lookup system

A Theme is not a second resolution mechanism alongside Environment (`theme_environment_spec.md` §9). It is a batch of `EnvironmentContext::set` calls:

```rust
pub trait Theme {
    fn apply(&self, env: &crate::environment::EnvironmentContext);
}
```

`crates/elwindui-core/src/theme.rs` contains this trait plus Semantic Style's `BrushStyle`, `ResolvedValue<T>`, and framework Environment Keys (Issue #97). There is no `EnvironmentOverrides` type distinct from `EnvironmentContext` — the specification's illustrative `fn apply(&self, env: &mut EnvironmentOverrides)` is non-normative on this point. `EnvironmentContext::set` already has exactly the right shape for a Preset to call directly: it takes `&self` (interior-mutable cells), so a Theme's `apply` needs no exclusive borrow of the context, and re-applying a different Theme to the *same* context re-mutates existing cells in place, which is what makes switching Themes at runtime reach every live subscriber for free (see "Change propagation" below).

### `#[elwindui::theme]`

```rust
#[elwindui::theme]
struct OceanTheme {
    #[theme(value = Brush::Solid(Color::rgb(0, 166, 200)))]
    tint: Brush,
}
```

is a Rust-only frontend (`elwindui-codegen/src/theme_frontend.rs`, mirroring `environment_frontend.rs`'s shape — it never enters the DSL/`view!` parser, the same way `#[elwindui::environment_key]` doesn't). For each `#[theme(value = expr)]` field, the frontend first resolves the field's own identifier through `component_frontend::lookup_same_crate_environment_key`. If no user Key exists, Issue #97's fixed semantic names resolve statically to the corresponding framework Key. Any other unresolvable field name is a macro-expansion-time error, not a runtime one — consistent with `dsl_spec.md` §13 rule 34/35's treatment of `#[environment(name)]` itself. No runtime string-keyed fallback is introduced.

The macro discards the parsed struct's fields entirely (schema-only, exactly like the old `theme_definition` macro's field list) and emits a zero-sized marker struct plus a `Theme` impl:

```rust
pub struct OceanTheme;

impl elwindui::core::theme::Theme for OceanTheme {
    fn apply(&self, env: &elwindui::core::environment::EnvironmentContext) {
        env.set::<TintEnvironment>(Brush::Solid(Color::rgb(0, 166, 200)));
    }
}
```

`env.set::<KeyType>(expr)` is itself the field-type check — a `#[theme(value = ..)]` expression whose type doesn't match the resolved Key's `Value` is a straightforward rustc type error at that call site, so the frontend does not need its own duplicate type-compatibility validation.

### Application boundary — `application_environment()`

At the time of #96, Environment resolution was construction-time and ambient-stack-based (this has since changed twice — see `## Environment` below for the current, mount-time mechanism, CI-5/CI-6 of Issue #80): a value only reached a component if that component was constructed while some entered `EnvironmentContext` was ambient. Before #96, nothing in the workspace ever called `EnvironmentContext::enter()` outside tests — `EnvironmentContext::current()`'s fallback (a fresh, unshared `EnvironmentContext::root()`) was the only context any real application ever observed, so a Theme applied to *some* context would not have been observable by already-constructed (or even not-yet-constructed, on a different accidental root) components.

#96 closes this gap with one new piece of API, in `crates/elwindui-core/src/environment.rs`:

```rust
/// The process's single persistent root `EnvironmentContext`. Lazily created once per thread,
/// then reused — unlike `EnvironmentContext::root()`, which always allocates an unrelated new
/// state. A `Theme::apply` call against this context is what a whole application observes.
pub fn application_environment() -> EnvironmentContext;
```

At #96's introduction, each backend's `run()` (`elwindui-backend-appkit`/`elwindui-backend-winui3`'s `app.rs`) held `application_environment().enter()` for the run loop's entire lifetime so construction anywhere observed it as ambient. **This `.enter()` call is removed as of CI-6 of Issue #80** — `EnvironmentContext::current()`/`.enter()`/the ambient thread-local stack no longer exist at all (`## Environment`, "Resolution and component integration" and "Alternatives considered", below); a generated component's `mount()` calls `application_environment()` directly, a plain deterministic function reachable from `startup()` and from any later event callback alike, with no ambient state to enter. An application applies a Theme at any point — typically once before/inside `startup()`, and again later from a click handler to switch — by calling `SomeTheme.apply(&elwindui_core::environment::application_environment())` (or the `elwindui::core::environment::application_environment()` facade path).

### Scope reduction relative to the old model (accepted, 2026-08-13)

Two capabilities the old Theme system had are **not** carried into the Preset model by #96 — both confirmed with the user during design, not silently dropped:

- **No per-Window Theme override.** The old `Window.theme: Option<ThemeHandle>` prop is deleted, not reimplemented. Reproducing it correctly needs a Window-scoped Environment override that takes effect *before* the Window's content subtree is constructed — but `Window.content` is a `#[prop(content: Rc<dyn UIElementExt>)]` (an already-built value), so by the time `set_content`/`set_theme` could run, the content's own `#[environment(name)]` fields have already resolved against whatever was ambient at the *caller's* construction point. Doing this correctly needs the same "wrap a contiguous child range's construction in one `enter()`/drop block" codegen support `EnvironmentScope` (#100) needs — out of scope for #96. A future issue can restore per-Window override once #100 lands, by having a Window with an explicit `theme` override behave as an implicit `EnvironmentScope` around its own content.
- **No automatic native-control default-appearance styling.** The old `SystemTheme` manifest and each backend's pull-based `sync_background`/`sync_text_style` (`native_ui/control.rs`) resolved ~85 standard tokens with a hardcoded fallback chain, so an app could restyle native buttons/text boxes/etc. through a Theme with zero extra declarations. #96 deletes this outright; native controls always render with their platform's own default appearance now. This does not regress the *default* (unthemed) appearance — an unset standard token already resolved to `PlatformDefault` ("do nothing") before #96 — it only removes the *capability* to override it through a Theme, until Semantic Style (#97) and Native Style (#98) reintroduce an Environment-driven equivalent.
- A consequence of dropping native-control styling: the OS light/dark **appearance-changed observation** each backend's `inner/window.rs` used to translate into `ThemeHandle::set_appearance` (feeding the now-deleted `sync_background`/`sync_text_style`) has no remaining consumer and is deleted too. Native controls still follow OS light/dark mode automatically (the platform toolkit does that on its own for an unstyled control) — only Theme-driven re-styling in response to that OS change is gone, consistent with the point above.

### Change propagation

A Theme switch is just `EnvironmentContext::set` calls on `application_environment()`, so it reuses Environment's own per-key subscriber mechanism unchanged (see `## Environment`, "Change propagation" below) — only the components with a live `#[environment(name)]` field on an overridden key re-run. There is no separate Theme-level revision counter or `ThemeChangeImpact` classification; Environment's finer-grained, per-key notification already provides exactly this without a second invalidation system layered on top (`theme_environment_spec.md` §36's memory policy — "必要なControlだけStyle参照").

### Alternatives considered

- **A distinct `EnvironmentOverrides` type for `Theme::apply`**, matching the specification's illustrative `fn apply(&self, env: &mut EnvironmentOverrides)` literally: rejected. `EnvironmentContext::set` already takes `&self`, so introducing a second, `&mut`-taking type would only add a translation layer with no behavioral benefit — the same non-normative-illustration situation the `## Environment` section's own "Alternatives considered" already documents for `EnvironmentContext::current()`/`enter()` versus the specification's constructor-threading sketch.
- **Preserving a variant-enum-per-Theme-type shape** (the old `ThemeFactory::Variant`/`ThemeController::set_variant`): rejected. The specification's Preset model has no variant concept — each named look (`OceanTheme`, `SolarizedTheme`, ...) is its own `#[elwindui::theme]` type/instance; "switching" is applying a different instance to the same `EnvironmentContext`, not selecting a variant within one type. This is strictly simpler and needs no `ThemeFactory`-equivalent trait.
- **Keeping `SystemTheme`'s fallback-chain machinery running internally (not exposed via the deleted DSL) until #97/#98 land**: rejected per explicit user decision (2026-08-13) in favor of full, immediate deletion — see "Scope reduction", above.

## Semantic Style

Issue #97 adds a narrow static DSL → Environment → concrete-property path; it does not recreate the removed Theme token runtime or introduce a generic Binding API.

### Types and framework keys

`crates/elwindui-core/src/theme.rs` owns `BrushStyle` and generic `ResolvedValue<T>` because both describe semantic appearance resolution rather than graphics primitives. `BrushStyle::Value(Brush)` is the concrete terminal. Each semantic role maps to one public zero-sized `EnvironmentKey<Value = BrushStyle>` whose default is `BrushStyle::PlatformDefault`.

The code generator has a fixed compile-time table for the eleven framework names (`primary`, `secondary`, `tertiary`, `foreground`, `background`, `window_background`, `tint`, `selection`, `separator`, `placeholder`, `link`). Same-crate user declarations remain the first lookup target; only a miss falls back to this table. `#[environment(name)]`, `EnvironmentScope`, and `#[elwindui::theme]` all share that resolution function. The generated Rust names concrete Key types, so no string survives into runtime lookup.

`BrushStyle::resolve` follows aliases through the effective `EnvironmentContext`. A fixed role bitset detects a repeated role without allocation; a cycle resolves to `ResolvedValue::PlatformDefault`. `Value(Brush)` and `PlatformDefault` terminate immediately.

`core::theme::platform_prefers_dark()` is the matching appearance query: backends register it through the doc-hidden `set_platform_appearance_provider` hook (AppKit: the app's `effectiveAppearance` best match against Aqua/DarkAqua; WinUI 3: the forced `appearance`, or under `System` the OS app mode read from the `UISettings` background color). Text and glyphs left at the platform foreground are drawn in the platform's dynamic color, which no concrete value exposes, so self-drawn chrome that must match them (the custom tab palette) asks this instead of guessing from the text backend's fixed default foreground (Issue #347).

`core::theme::platform_accent_color()` is a separate query, not a resolution step: `resolve` still never materializes `PlatformDefault`. Backends register it in `init()` through the doc-hidden `set_platform_accent_provider` hook (WinUI3 `UISettings` accent, AppKit `controlAccentColor` in sRGB). Self-drawn framework chrome that must stay visible under an unset `Primary` (Docking active/target chrome, the custom tab active marker) uses it as its fallback; it is read when that chrome is created or refreshed.

### Brush-property codegen

The semantic Brush surface is deliberately limited to the existing `foreground`, `background`, `fill`, and `stroke` DSL properties. Capability is declared beside the property rather than inferred from those spellings: ordinary class properties use `#[prop(semantic_brush, ..)]`, while `#[text_style]` marks its injected `foreground` field as semantic-brush capable. Same-crate `TypeInfo` retains this marker; cross-crate builtin use defers both the capability query and value application to `__elwindui_props_{Name}!(@is_semantic_brush ..)` / `@set_with_environment`. Therefore an unrelated user property named `fill` or `foreground` keeps its declared type and setter semantics.

The concrete Rust setters stay `Option<Brush>`-shaped. At construction and resync, generated code converts only a marked property's authored expression through `Into<BrushStyle>`, resolves it against the node's effective mount-time context, calls the existing setter for `ResolvedValue::Value`, and calls the existing `@clear`/`clear_*` path for `PlatformDefault`. `From<Brush>`, `From<Color>`, and `From<&str>` preserve existing concrete DSL forms.

An `EnvironmentScope` marker's derived context is retained in a generated `OnceCell<EnvironmentContext>` so later semantic resync uses the same scope rather than the component's outer context. Scope override expressions are replayed before child property resync when a component dependency changes.

### Change propagation and lifetime

A component whose planned view contains at least one semantic Brush property installs one deduplicated subscription set for the framework semantic Keys on its mount context. A notification upgrades the component's existing weak self and calls its generated `resync`; each semantic property then resolves against its retained effective context. Existing `__property_changed_subscriptions` ownership cancels these listeners when the component is released. Components without semantic Brush properties allocate no listeners.

### Backend boundary

No backend API is added by #97. Native properties already expose `clear_*` paths that restore toolkit appearance; self-drawn foreground/background/fill/stroke clear to their existing inherited, transparent, or no-paint defaults. Core never invents a platform color for `PlatformDefault`.

### Test strategy

- core unit tests cover concrete resolution, defaults, alias chains, and cycles;
- codegen tests cover the static framework-Key fallback and semantic set/clear emission;
- facade integration tests compile and execute `TextBlock.foreground`, layout/native `background`, and shape `fill`/`stroke`, including Theme/Environment changes and `EnvironmentScope`;
- existing concrete Brush/Color/string tests remain unchanged as compatibility evidence.

## Native appearance (Issue #370)

`theme_environment_spec.md` §6a. `Appearance` and the framework key `AppearanceEnvironment` live in `crates/elwindui-core/src/theme.rs`; codegen resolves the bare name `appearance` for both reads and writes (`component_frontend::lookup_builtin_appearance_key`), after same-crate user keys and the Semantic Style keys, so a Theme carries the native appearance like any other preset value.

Core does not interpret the value. `observe_application_appearance` (hidden backend hook) calls the backend's apply function with the application environment's current value and again on every change, and returns the `Subscription` that owns the listener. Only the application environment is observed, so a value written into a derived context is readable but has no native effect; subtree appearance would need a native anchor element that `EnvironmentScope` deliberately does not create.

On AppKit the forced appearance also changes `NSApp.effectiveAppearance`, which is what the `platform_prefers_dark()` provider reads (#347). This is intentional and specified (§8): the self-drawn chrome palette must match the dynamic label color, which resolves against the same effective appearance. The owner chose this over pinning the provider to the OS preference (PR #372 review).

Runtime following (Issue #370): the last published `platform_prefers_dark()` value is the framework-internal application-environment key `PlatformAppearanceKey` (not resolvable from the DSL). Backends call the hidden hook `notify_platform_appearance_changed()` after applying `appearance` and when the OS app mode changes; it re-queries the provider and writes the key only when the value differs, so an unchanged notification repaints nothing. `observe_platform_appearance` subscribes to it: `CustomTabView` (which cascades to its items, strip and glyphs) and `CustomGridSplitter` subscribe on mount and release on unmount, and `DockingControl` includes the value in its `RuntimeThemeSignature`, so its retained chrome refreshes once per change. Theme-authored concrete colors never consult it. Appearance-only notifications have their own entry points, separate from the explicit Theme refresh: `CustomTabView::refresh_appearance` (cascading to items and the close/pin/add buttons), `CustomGridSplitter::refresh_appearance` and `RuntimeRealization::refresh_appearance` (auto-hide popups and group headers; tab views follow on their own, so nothing is refreshed twice). Each is gated by whether its foreground resolves, through any semantic alias, to `PlatformDefault`; a concrete foreground does no work. When gated in, they recolor in place: palettes change only when the classification changes, glyphs keep their `IconSourceElement` and get a new `IconSource` (same size, so only rendering is invalidated), and no children are cleared or added. `DockingControl`'s `RuntimeThemeSignature` no longer carries the appearance. `observe_platform_appearance` is public for apps. `follow_system_theme(light, dark)` builds on it. There is one follower per application, and a generation guards stale handles and callbacks. A single non-reentrant runner serves it: a request made while an application runs (an effective-appearance change, or a replacement from inside a Theme) only marks it pending. The runner then repeats once with the newest follower when the follower was replaced or the effective value moved, so applications never nest and no borrow is held across Theme code. Each application first clears a forced `appearance`, then reads `platform_prefers_dark()` and applies the matching Theme under a scoped, unwind-safe `EnvironmentContext::filter_writes::<AppearanceEnvironment>()` on the application environment. The Theme's own `appearance` write is therefore dropped before it can publish a forced value. Ordinary `Theme::apply`, derived contexts and same-name user keys (distinct types) are unaffected. A post-apply clear was rejected: Environment writes notify synchronously, so it would publish a transient forced appearance and could recurse through the backend's notification. Alternatives rejected: polling (wakeups, latency), making the framework derive dark colors (a Theme is app-authored), recreating controls (retained content is never recreated), and WinUI `ActualThemeChanged` alone (it does not fire for a forced root when the OS changes).

Backend mapping: WinUI 3 writes `FrameworkElement.RequestedTheme` on its theme roots (see `winui3_backend_design.md`, "Theme and text"); AppKit writes `NSApp.appearance` (`nil` / Aqua / DarkAqua); GTK4 has no mapping yet.

Alternatives rejected: a demo-only change (every app keeps the mismatch); making an explicit `foreground` override every native visual state (not WinUI semantics); a separate imperative `set_appearance()` (a Theme preset could not carry it).

## Environment

### Context

`EnvironmentContext` is a small `Clone` (`Rc`-backed) handle holding a set of typed entries, one per `EnvironmentKey`. Each entry is a reactive cell. A context created by `derive()` shares every entry it does not override with its parent by `Rc` identity, and allocates a fresh cell only for the keys the caller overrides — mirroring `ThemeContext`'s "derive, don't mutate" rule for the application/Window relationship, but per-key rather than per-context.

Lookup is by `EnvironmentKey::Value`'s type, resolved through the key's `TypeId`; there is no string-keyed path (`theme_environment_spec.md` §2, `dsl_spec.md` §4/§8).

`application_environment()` (added by Issue #96 — see `## Theme`) is the one process-lifetime exception to "every context is created and owned by whatever derived it": a lazily-initialized, thread-local persistent root, reused across calls rather than re-allocated. Every generated component's `mount()` calls it directly (CI-6 of Issue #80 — no ambient `.enter()`/thread-local stack is involved), so construction anywhere in the application, including from an event callback with no natural parent Component, observes overrides applied to it. Nothing else in this section changes because of it — it is an ordinary `EnvironmentContext`, just one with a well-known, stable identity an application (or a Theme) can target deliberately.

### Resolution and component integration

**Environment resolution is mount-time, not construction-time** (revised 2026-08-13, CI-5 of Issue #80's Component construction/mount/build lifecycle refactor — see `component_lifecycle_design.md` §4/§4a/§4d for the full lifecycle model this section now assumes; this reverses the 2026-08-12 "construction-time, not attach-time" decision recorded below in "Alternatives considered," with the reasoning for the reversal recorded there). `Component::new()` creates the logical instance only; `mount(environment: EnvironmentContext)` (introduced in CI-3, made load-bearing for descendant construction in CI-4) establishes the component's effective `EnvironmentContext` — stored in `self.__mount_environment: OnceCell<EnvironmentContext>` — before `__build_view()` resolves this component's own `#[environment(name)]` fields and, in turn, before any descendant element (including a nested user component's own constructor arguments) is built. This is still not Visual-Tree-attachment-based the way `ThemeContext`'s visual-host lookup or WPF's `ResourceDictionary`/`DynamicResource`/Flutter's `InheritedWidget` are (none of those apply here — ElwindUI has no Visual Tree yet at the point `#[environment(name)]` fields resolve, since descendant construction itself happens from the *same* `__build_view()` call, immediately afterward) — but it is no longer tied to the Rust call stack either.

`#[environment(name)]` fields resolve from `self.__mount_environment.get().expect(..)` (never absent at this point — `mount()` always sets it before `__build_view()` runs) inside `__build_view()`, overwriting each field's already-allocated `Cell`/`RefCell` storage (seeded with `K::default_value()` in `construct()`, since a struct literal cannot leave a field unset and the real value isn't known until mount). The live-update subscription installed afterward reads the same `self.__mount_environment` to `.subscribe::<K>(..)`. There is no longer a separate, ambient-captured `__environment: EnvironmentContext` field distinct from `__mount_environment` — CI-5 deleted it; every view-bearing component already carries `__mount_environment` unconditionally (CI-3's build-idempotency guard), so reusing it for Environment resolution adds no new per-component field, only a new *reader* of an already-present one.

`mount()`'s own `environment` argument is supplied by `application_environment()` (CI-6 of Issue #80, revised 2026-08-13 — `EnvironmentContext::current()`/`.enter()`/the ambient thread-local stack are removed from the codebase entirely; `on_constructed()`/`new()` call `application_environment()` directly, a plain, deterministic, non-stack function). This is not yet genuine explicit tree/parent propagation — until `EnvironmentScope` (#100/CI-7) or a Window-level override (CI-8) needs a component to receive something *other* than the single process-wide `application_environment()`, there is only one `EnvironmentContext` in play anywhere in a running application, so `application_environment()` is what every `mount()` call resolves against regardless of tree position. The *observable* resolution timing and values are unchanged from CI-5's revision of this section (the same singleton context still ends up being what `mount()` resolves against) — what CI-6 changed is *only* the mechanism by which `mount()`'s argument is obtained (a plain function call, not a thread-local stack read), which also resolves Issue #80's unresolved question #6: code inside an event callback with no natural parent Component can call `application_environment()` exactly the same way construction-time code does, with no special-casing.

No DSL-visible API accepts or passes an `EnvironmentContext`; `#[environment(name)]` (`dsl_spec.md` §4, explicitly not a constructor argument) remains the only surface a component author writes. `#[environment(name)]` fields still subscribe using the same generated typed per-component notification path used for `#[prop]` (`{Component}Property`, `docs/design/runtime/state_management_design.md`); no generic runtime `Binding` object is introduced for Environment.

### `EnvironmentScope` (implemented — closes Issue #100, CI-7 of Issue #80)

`EnvironmentScope` is a codegen-time `view!` construct, not a `UIElement` — it produces no render node. Its implementation derives an overridden context (`derive()` off the enclosing scope — the component's own `self.__mount_environment`, or the *outer* scope's own already-derived local variable for a nested `EnvironmentScope`, so a chain of nested scopes composes correctly — then `set()` for each declared override) and mounts each of its children against that derived context explicitly, instead of each child auto-mounting itself against `application_environment()` (the CI-6 default).

Making that possible required one addition beyond CI-3/CI-4/CI-6's mechanisms — the first `elwindui-macros` change since CI-3 (`crates/elwindui-macros/src/class.rs`): every view-bearing component gets a second, unconditionally-generated constructor alongside `new()`, `__new_unmounted(..)` (`#[doc(hidden)] pub`), which runs identical construction but *without* the automatic `mount()` call `new()`'s own generated body makes. `EnvironmentScope`'s generated code calls `Child::__new_unmounted(args)` then `child.mount(derived_environment.clone())` explicitly. This is a per-*call-site* choice, not a per-*class* flag — the same reusable component type may be constructed ordinarily in one place in a view and inside an `EnvironmentScope` in another, so gating this on a `#[class]`-level attribute (considered and rejected) would not have worked.

`elwindui-codegen`'s child-element planning (`plan_element`/`plan_children_in_scope`) detects a bare `EnvironmentScope { .. }` child by its literal type name (`EnvironmentScope { key: value, .. }` parses as an entirely ordinary `ElementNode` — no dedicated DSL grammar was needed, unlike `if`/`match`/`for`) and plans it as a lightweight marker `PlannedNode` (`ENVIRONMENT_SCOPE_MARKER`, mirroring `DYNAMIC_CHILD_SLOT_MARKER`'s "never a real resolved type" convention) carrying the scope's own override attributes, pushed *before* any of its children — the one place this planning deliberately breaks the flat model's usual post-order (children-before-parent) convention, since the scope's own `let #binding = <outer>.derive(); ...;` statement must exist before any child construction statement that names it. Each of the scope's own children is tagged (`PlannedNode::environment_scope: Option<syn::Ident>`) with that local variable's name, consumed by `emit_construction`'s `has_view` branch to choose between the ordinary `Type::new(args)` path and the `Type::__new_unmounted(args); binding.mount(scope_var.clone());` path.

**Known limitation**: only a bare literal element written directly inside `EnvironmentScope { .. }` receives scope-aware mounting today. An `if`/`match`/`for` written directly inside an `EnvironmentScope` falls back to the ordinary, non-scoped dynamic-region path for its own descendants (as if no `EnvironmentScope` were present) rather than failing to compile — `dsl_spec.md` §5 documents this as a residual gap, not a rejection.

### Change propagation

Setting a value through `EnvironmentContext::set` notifies only the components that hold a live subscription to that specific key's cell — not every component under a context that shares an ancestor. This is deliberately finer-grained than `ThemeContext`'s single monotonically-increasing revision (see "Alternatives considered"); the two invalidation mechanisms are independent and Environment does not reuse or extend the Theme revision counter.

**Effective-value subscriptions and `clear` (Issue #138).** A subscription follows the key's *effective* value on its context, not only the cell it first resolved to:

- `EnvironmentContext::subscribe::<K>` registers its listener on the currently resolved cell through a **guard**. It also registers one **re-resolution hook** for `K` on its own context and on every ancestor (`EnvironmentState::topology`).
- A context's first `set::<K>` (a new own cell) and a `clear::<K>` (its own cell removed) run that context's hooks for `K`. Each hook re-resolves its subscription's context. If the effective cell changed, it commits the new registration first (new cell, new guard, new generation), detaches the old guard, then notifies once.
  - Subscriptions of descendants are reached because they registered on every ancestor.
  - Siblings are unaffected, and so are descendants that override `K` themselves (their effective cell does not change).
- Every registration has its own generation, and its guard delivers only while the subscription is active **and** that generation is still the current registration's. Registration identity, not cell identity, decides: a notification snapshot holding the guard of a replaced registration is a no-op, even when the subscription has since returned to that same cell (A→B→A within one notification). So is a snapshot taken before a cancellation. Committing a new registration invalidates the old guards before the old registration is released, and cancellation clears the active flag before it detaches anything.
- `set` on a context that already owns `K` still mutates that cell in place; this is the ordinary path.

### Backend interaction

Environment resolution is entirely an `elwindui-core`/`elwindui-codegen` concern. It does not read from or write to backend state and does not depend on backend helper/host nodes in the Visual Tree (`theme_environment_spec.md` §2). Backends observe only the already-resolved values a component reads — the same way they already observe an ordinary `#[prop]` value — never `EnvironmentContext` itself.

### Ownership and lifetime

`EnvironmentContext` and its cells are `Rc`-owned and shared. No per-`Control` allocation happens beyond the cells an `EnvironmentScope` override (or a root default) actually creates. A component that declares no `#[environment(..)]` field subscribes to nothing and pays no cost beyond holding the cloned context handle (`theme_environment_spec.md`/spec §35–36 memory policy).

A subscription (Issue #138) owns its registration (current cell, guard and generation) and its hook. Contexts hold the hooks only in their `topology` lists, cells hold only guards, and hooks and guards reach the subscription and context weakly. Dropping the `Subscription` deactivates it, then removes its hook from every context on its chain and its guard from its current cell. A borrowed list (a notification in progress) is skipped safely because the guard is already inactive.

Cost: subscribing is O(depth) hook registrations. A topology change (a first override or a clear) runs the hooks registered on that one context for that key, each an O(depth) resolution. An in-place value change costs exactly what it did before.

### Alternative: per-context effective-slot relays (superseded; not implemented)

The design first approved on Issue #138 described a per-context, per-key **effective slot**: a slot relays the context's own cell or its parent's slot, descendant slots chain to parent slots, and subscribers attach to their context's slot. The implementation uses the per-subscription hooks above instead. The two differ as follows:

- **Ownership:** relays would be shared objects owned by contexts, lazily created per (context, key) and kept alive by their subscribers and child slots. Hooks are owned by each subscription, and contexts hold only removable references.
- **Complexity:** a relay chain is O(depth) once per (context, key) and O(1) per extra subscriber. Hooks are O(depth) per subscriber. A topology change is proportional to the affected relays or hooks in either model.
- **Stale delivery:** both models need the same liveness and current-registration (generation) guard on the relay or listener. The guard, not the topology structure, is what rules out stale notifications.

The repository owner approved the hook model in place of the relay design on 2026-11-29 (Issue #138). It was chosen because it adds no new long-lived objects to contexts and keeps release purely subscription-driven. If subscriber counts on deep chains become a measured cost, the relay model can replace the hooks without changing the public API or the delivery semantics.

### Test strategy

Propagation/invalidation coverage (Issue #84 acceptance criteria):

- an unmodified key resolves to the same cell (`Rc` identity) across parent and child contexts;
- an `EnvironmentScope` override allocates a new cell only for the overridden key; sibling keys keep their parent's cell identity;
- a value change on a cell resyncs only the components that read that key, not unrelated siblings sharing the same context;
- `EnvironmentContext` threading through nested child component construction is correct independent of Visual Tree attach order;
- `#[environment(...)]` combined with `#[param]`/`#[prop]`/`#[state]`/`#[bindable]`, and an unresolvable `#[environment(name)]`/`EnvironmentScope` key, are rejected at macro-expansion time (`dsl_spec.md` §13 rules 33–35), not at runtime.

### Alternatives considered

**2026-08-12 "construction-time, not attach-time" decision — reversed 2026-08-13 (CI-5 of Issue #80).** This document previously recorded, as a confirmed design-review outcome, that Environment resolution must stay construction-time because ElwindUI's `view!` builds a component's descendant tree synchronously, before any `UIElement`/Visual Tree exists to attach to, and that an *explicit hidden constructor parameter* threaded through every child construction call had already been tried and rejected (Issue #84/PR #101) in favor of the thread-local ambient stack, specifically because constructor-threading would have touched every generated constructor signature in the workspace regardless of whether a component uses Environment.

The repo owner explicitly authorized reversing that decision as part of Issue #80's Component construction/mount/build lifecycle refactor (see `component_lifecycle_design.md`, the tracking document for that initiative). Resolution is now **mount-time**: a component's `#[environment(name)]` fields resolve from the `EnvironmentContext` its own `mount(environment)` call received (§"Resolution and component integration", above), not from a second, independent ambient read performed inside `construct()`.

**Why this does not repeat the 2026 constructor-parameter-threading mistake**: `mount(environment: EnvironmentContext)` is not a parameter added *because of* Environment — it is a lifecycle primitive every view-bearing component already has (Issue #80's CI-3), introduced independently of whether that component consumes Environment, to separate logical construction (`new()`) from initial view build. Reading `self.__mount_environment` inside `__build_view()` therefore adds no new parameter, no new struct field, and no new codegen footprint to a component that declares no `#[environment(..)]` field — `__mount_environment: OnceCell<EnvironmentContext>` is already unconditionally present (it is CI-3's own build-idempotency guard), so an Environment-consuming component's `#[environment(name)]` fields are simply one more *reader* of a field that already exists for an unrelated reason. This is the structural difference from the rejected 2026 approach: that one meant every nested `Type::new(args)` call site gained a new argument whether or not the callee cared; this one means an Environment-consuming component's *own* field-resolution code reads a value that was going to be computed and stored on `self` regardless.

The remaining rationale below is unaffected by this reversal and still holds:

- **A single monotonic revision counter per `EnvironmentContext`**, mirroring `ThemeContext`: rejected. It would force every Environment-consuming component under a context to re-check on any override anywhere in that context rather than only the specific key it reads, contradicting the specification's "必要なControlだけStyle参照" memory policy and giving Environment coarser invalidation than the narrower Theme-token surface it is meant to complement.
- **String-keyed dynamic lookup**: rejected per the specification's explicit prohibition and to keep resolution statically typed and checkable by `elwindui-codegen` at macro-expansion time rather than deferred to runtime failures.
- **Resolving Environment purely through Visual Tree attachment** (`ThemeContext`'s visual-host lookup, WPF's `ResourceDictionary`/`DynamicResource`, Flutter's `InheritedWidget`): still not what ElwindUI does, even after this reversal — there remains no Visual Tree node to attach to at the point `#[environment(name)]` fields resolve (mount-time precedes descendant construction within the same `__build_view()` call, it does not follow a completed Visual Tree the way those systems' attach-time resolution does). Mount-time is a middle ground this section's original two-option framing (construction-time vs. attach-time) did not consider: neither tied to the Rust call stack (like ambient construction-time) nor tied to a completed Visual Tree (like true attach-time).
- **An explicit hidden constructor parameter threaded through every child construction call** (`elwindui-codegen`'s `build_component_args`/`emit_construction`): still rejected, for the same reason as before (Issue #84/PR #101) — it is *not* what `mount(environment)` is; see the reversal rationale above for why `mount()` avoids this specific failure mode while a bare constructor parameter would not have.
- **SwiftUI's `@Environment` as the literal model for the chosen mechanism**: an earlier version of this document described the (now-removed) thread-local stack as working "the way SwiftUI's `@Environment` ... works." That comparison was already corrected once (SwiftUI resolves by tree position in a persistent, re-diffed attribute graph, not call-stack nesting — closer to Flutter's `InheritedWidget`/`BuildContext`; Compose's `CompositionLocal` was the closer analogy for the ambient mechanism). With ambient thread-local propagation itself now superseded by mount-time propagation, ElwindUI's mechanism has moved further *toward* the tree-position-based family (SwiftUI/Flutter) — `mount(environment)` propagates along the explicit mount/tree relationship established in CI-4, not along the Rust call stack — though it remains a from-parent explicit-argument model, not a re-diffed persistent graph.
