# ControlTemplate runtime and codegen design

Normative contract: [`../../specs/control_template_spec.md`](../../specs/control_template_spec.md)

Tracking: [#187](https://github.com/puchinya/elwindui/issues/187)

## 1. Runtime values and ownership

`ControlTemplate<C>` privately stores a deferred typed factory
`ControlTemplateContext<C> -> Rc<dyn UIElementExt>`. The target is statically
constrained by `C: ControlExt + 'static`; no target strings, `Any`, reflection,
or downcast are used. The context carries the strong target only during factory
execution and the effective `EnvironmentContext`.

`Control` owns one private `template_root`, a single-assignment typed provider,
and the private `Unapplied`/`Applying`/`Applied`/`Failed` application state.
Installation remains centralized in `__set_template_root()` and removes the
old Visual edge before attaching the new one. `__prepare_template_presentation()`
remains the virtual hook; the ContentControl override enables template mode and
preserves logical content. The provider captures only a `Weak<C>` and exposes
the Core-internal prepare, build, and post-application operations; it never
owns the target strongly.

## 2. Authoring pipeline

The component frontend recognizes two presentation pseudo-fields. They are
mutually exclusive, except that a `body:` holding only top-level settings may
sit next to a `template:`:

```text
body: view! { ... }
    -> ordinary component composition

template: template_view!(|alias: Self| { ... })
    -> typed ControlTemplate<Self> default factory

body: view! { settings only } + template: template_view!(..)
    -> the Control's own top-level settings, applied to the Control itself,
       and its typed ControlTemplate<Self> default factory
```

The settings-only `body:` adds no runtime and no reserved name. The frontend
parses it with the ordinary view-body parser and stores its settings as the
template `ViewDef`'s root-level attributes, the same position they take in a
composed `body: view!`. The
composed-root wiring that applies root-level settings to a composed component
itself at construction (initial values in `construct`, field resync, `on_*` and
`#[shortcut]` wiring) is therefore the single application path. The template
compiler receives only the visual tree (`template_visual_body`). Because a
template component's `__build_view` returns after installing its template
provider, it wires the composed root's own node (and only that node) there,
after forwarding to its generated base levels, and subscribes to its own and its
base's property changes; an embedded template level wires the same node from
`__elwindui_wire_embedded`. Its resync methods touch only that node: the
template instance owns the template body's nodes. A setting that reads a field
gets its initial value at the end of `construct`, through those resync methods,
since the value it reads exists only then. Base settings therefore apply before
derived ones, and use-site settings after both.

These settings observe their sources with the ordinary root mechanisms, at every
composed level:

- `#[bindable]` and store owner paths are subscribed, rebound and released through
  an owner graph built from the `body:` settings alone.
- An `#[environment(..)]` field is resolved at mount and subscribed. The Control
  then applies the settings that read it through that field's own property
  resync, with no help from a parent. A setting that reads it therefore takes the
  mounted (possibly scoped) value, as on an ordinary composed root, and follows
  later changes until unmount.
- Semantic-brush settings are left out of the construct-time pass.
  `__elwindui_apply_control_brushes` resolves them against the mount Environment
  at mount, and again on every theme change. A theme change refreshes only these
  brush settings. It never replays other settings, so a use-site value keeps
  winning until its own source changes.
- Whether a setting is a semantic brush is asked of the declaring class's props
  macro when the property is inherited from an ancestor the expansion cannot
  resolve, the same path its setter takes.

A property the expansion cannot resolve, because it is inherited from a
class-backed or external ancestor, goes through the declaring class's props
macro, both on an ordinary element and in a `for` item. Resync uses
`@set_with_environment` and two-way binding uses `@set_on_change`, which is
forwarded up the chain. A name that no ancestor declares, and `<=>` on a
property that is not two-way, remain compile errors.

A template body cannot carry top-level settings. Before #362 they were folded
into the template root and also applied to the Control, so a self-drawn Control
had two tab stops and its handlers ran only on the template root: Tab reached
the root while `focus()` reached the Control without a got-focus. Mirroring
WinUI, where a `ControlTemplate` is visual tree only and `IsTabStop`/input
handlers belong to the Control, the lowerer rejects them for component defaults
and standalone templates alike, with a diagnostic naming both destinations.

A generated component's `TypeInfo` knows only the ancestors the current
expansion resolves. An attribute it does not declare, such as `tab_stop` or
`on_got_focus` inherited from `UIElement`, is applied through the component's
props macro, which reaches the declaring ancestor, exactly as for an external
element; it is never dropped.

`template_view!` reuses the existing View AST/parser and enters the same
semantic planner/emitter used by ordinary `view!`. The shared lowerer owns
construction, metadata/property and content lowering, event/lifecycle wiring,
dynamic regions, ContentPresenter handling, ownership, and Environment
propagation. There is no recursive `TemplateBackend` compiler. Only the
template adapter differs: it acquires the typed parent, records the
`TemplateProperty`/`WritableTemplateProperty` capability bounds, wraps the
compiled body in the deferred factory, and performs template-root replacement.
Standalone expressions declare their target in the same lambda header:
`template_view!(|alias: ConcreteTarget| { ... })`. Component defaults use
`Self` in that position. A reusable template is an ordinary Rust function
returning `ControlTemplate<ConcreteTarget>`; there is no separate named-template
frontend or marker attribute. All forms produce the same deferred factory
semantics and do not infer the target from Rust's expected type.

The template body uses the declared parent alias. Its property reads are
statically keyed `TemplateProperty` bounds on the explicit target; updates use
the same subscription/resync contract as component defaults and standalone
templates. Write sites add the stronger `WritableTemplateProperty` bound, so a
read-only target fails at compile time. Dynamic `if`/`match`/supported `for`
regions, root replacement, ContentPresenter validation, lifecycle hooks, and
nested component mounting are not separate runtime features of the standalone
form.

`on_update(field, ...)` keeps the existing unqualified selector list: `field` is
the property name such as `label`, not a parent-alias path such as
`alias.label`. Alias-qualified paths remain the syntax for reads, setters, and
bindings in the template body.

The target bound remains `C: ControlExt + 'static` for any valid non-
`NativeControl` target. A property-free template can therefore target a raw
framework/class-managed `Control` or `ContentControl`. A typed
`<alias>.<property>` path additionally requires the matching
`TemplateProperty<KEY>`, while `<alias>.set_<property>(...)` and two-way
bindings require `WritableTemplateProperty<KEY>`. Generated
Control-derived `#[component]` types provide these bridges from effective
property metadata; raw framework/class-managed `ControlExt` types are not
required to provide them in #187. No fake non-reactive bridge, runtime
reflection, or class-wide reactive-property redesign is introduced here.

The generated and runtime flows are:

```text
component parser
  template pseudo-field
      -> shared semantic lowerer/planner/emitter
      -> ControlTemplate<Self> default factory

mount
  effective Environment
      -> install provider specialized to the final concrete component type
      -> target wiring and on_mount
      -> template remains Unapplied

first explicit apply_template() or participating measure()
  Control state machine
      -> provider.prepare()
      -> exact typed Environment lookup at application time
      -> selected factory (or default)
      -> provider.build(environment)
      -> __set_template_root(root)
      -> mount/wire subtree
      -> provider.on_applied() / on_apply_template
```

The default factory is not executed if an Environment override supplies
`Some`. A cheap factory value may be stored in generated type metadata, but
template nodes, bindings, dynamic regions, and subscriptions are created only
by the selected factory. The generated mount path installs the provider; it
does not select, build, or attach the template root.

## 3. Environment selection

`EnvironmentContext` stores a generic `ControlTemplateEnvironment<C>` entry
whose value is `Option<ControlTemplate<C>>`. The key is distinguished by the
typed `C`/`TypeId`, so exact-type lookup has no base-type fallback or covariance.
`set_control_template::<C>(None)` is a real local entry and shadows an ancestor
`Some`; it selects the component default without removing the local cell.

Selection occurs once at the first successful application after mount. The
provider performs the exact `C` lookup in Core generic code, preserving local
`None` shadowing and the existing `Environment::derive()` inheritance. The
template slot is not subscribed for runtime replacement. An Environment change
before first application can affect selection; a change after application
cannot replace the committed root or rerun the factory.

## 4. ContentControl presentation

Raw ContentControl uses direct presentation: logical content is also a Visual
child. Template mode removes that direct edge while preserving the logical
parent. `ContentPresenter` subscribes to the inherited content change surface,
owns the Visual edge, and never changes logical ownership. The existing
validator allows zero or one static presenter and rejects multiple or dynamic
presenters. Content replacement and pre-mount transitions remain handled by the
existing weak/cancelable subscription and template-root paths.

`__prepare_template_presentation()` runs before provider factory build and
wiring so that logical content is no longer directly presented before a
`ContentPresenter` can acquire the Visual edge. Root attachment commits before
`on_apply_template`; descendant mount hooks triggered by attachment therefore
complete before that ordinary overridable hook runs.

For template application, the successful return from `__set_template_root()` is
the root-commit boundary. Attachment-triggered mount hooks are part of the
pre-commit operation. If one unwinds, the Control-local transaction runs the
existing subtree teardown, removes the failed root, clears any stale parent or
template-root reference, and resumes the original panic; the application state
becomes terminally `Failed`. `on_apply_template` begins only after that commit.

When the target is nested in a Window host-composition body, the Window stays
unmounted until its first `show()`, and its generated named child accessors are
not readable during that interval. A demo or application that needs logical
content pre-mount passes it through the initial `content:`/Param construction
path; the target receives it before this template's provider installation and first application. This
preserves the lifecycle boundary instead of adding a special pre-mount
template-accessor path.

For a generated component whose scalar content slot is supplied by an external
base shape, codegen forwards a named `content:` value through that shape's
exported setter protocol before the generated component mounts. The slot is not
duplicated into local component metadata, and the defining shape performs the
single concrete-to-trait conversion.

## 5. Validation boundaries

Frontend validation rejects a composed body next to a template, template on a non-
Control or NativeControl target, `Self` in a standalone template, legacy
`#[component(template = key)]`, invalid ContentPresenter placement, top-level
settings in a template body, and a `body:` next to a `template:` that
contains more than top-level settings.
Control-derived `body` declarations get a migration diagnostic. Cross-crate
trait and getter resolution remains a normal generated-Rust/rustc constraint;
no type-name dispatch is introduced.

## 6. Removed protocol

`component_body_presentation` is deleted rather than retained as a dormant
compatibility layer. The class macro emits no presentation query arm, and
generated props metadata contains no body-presentation mode. Any forwarding
macro infrastructure added solely for that protocol is removed or moved to a
separate issue if an independent generic use is proven.

## 7. Lifetime and dynamic content

Template instances use the existing weak-owner dependency and property
resynchronization machinery. The declared parent alias followed by `.foo` is a
typed getter with the same notification wiring as ordinary view bindings; the corresponding
`WritableTemplateProperty<KEY>` setter capability is emitted only when the
effective property has a real setter. Dynamic `if`/`match` and
supported `for` subtrees use the established ControlTemplate reconciliation;
ContentPresenter remains forbidden in dynamic regions. There is one active
template root and no runtime re-template operation. Every generated descendant
is mounted with the `ControlTemplateContext.environment` passed to the
selected factory rather than an ambient application context.

The dynamic-child host is resolved from the host's effective `#[content(...)]`
metadata and field shape. Scalar content materializes exactly one active branch
and replaces it through the effective setter. Collection content uses the
effective collection getter with `DynamicChildSlot`; this applies equally to
`Layout` and non-`Layout` collection hosts, including external shapes selected
through exported props metadata. No dynamic template path assumes
`LayoutExt::children` merely because a node is nested in a template.

For a generated component that directly declares a `Vec<Rc<T>>` content field,
the generated `DynamicChildHost<T>` mutates storage only while the slot is
reconciling, then calls the host's single commit hook after all slot borrows are
released. The hook shares the generated content setter's post-mutation helper:
dependent computed fields are recomputed and the content property is published
once. An unchanged concrete sequence does not publish. A derived component
that only inherits such a field has no generated forwarding host in merged PR #192;
that inherited shape is intentionally outside this implementation boundary and
is tracked in [follow-up Issue #194](https://github.com/puchinya/elwindui/issues/194).
It must not be made to work with a fake notification bridge.
