# ControlTemplate specification

Tracking: [#187](https://github.com/puchinya/elwindui/issues/187)

## 1. Scope

`ControlTemplate<C>` is a typed, deferred factory for the visual subtree of a
`Control`-derived value. `NativeControl` is excluded because its backend owns
the native visual structure. Mounting establishes the effective Environment and
installs the typed template provider, but selection and construction occur at
the first successful template application after mount. A mounted control is
not re-templated after successful application when an Environment value
changes.

## 2. Typed authoring

```rust
let template: ControlTemplate<MyButton> = template_view!(|button: MyButton| {
    Grid {
        TextBlock { text: button.label }
    }
});
```

`template_view!` is an expression-producing macro returning
`ControlTemplate<T>`. Its header is the single source of truth for both the
parent alias used in the body and the exact target type `T`; there is no target
inference from an expected result type. The alias uses the ordinary typed
getter/event wiring when the corresponding compile-time capability is present.
Component defaults and standalone expressions enter one shared semantic
lowering path. A reusable template is an ordinary Rust function returning the
appropriate `ControlTemplate<T>`, so it uses that same standalone form.
Ordinary `view!` and both template frontends use the same planner/emitter for
element construction,
metadata/property and content lowering, event and lifecycle wiring,
dynamic-region reconciliation, ContentPresenter restrictions, ownership, and
Environment propagation. Only typed-parent acquisition, template-property
capability bridging, factory wrapping, and template-root replacement are
template-specific.

### 2.1 Read and write capabilities

Template parent property access is split into two compile-time capabilities:

- `TemplateProperty<KEY>` provides a cloned getter and change subscription;
- `WritableTemplateProperty<KEY>` extends it with a typed setter.

Generated code implements the writable capability only for effective `#[prop]`
and `#[state]` fields that have a real setter. Computed, environment,
read-only, derived, and otherwise non-settable fields remain readable but do
not implement `WritableTemplateProperty<KEY>`. A template `<=>` binding or
`button.set_<field>(...)` therefore fails during Rust trait
resolution; it cannot become a runtime panic or silent no-op. Inherited
writable fields delegate through the composed base's existing typed setter,
without duplicating storage.

The `on_update(field, ...)` selector list remains an unqualified list of field
names such as `label` or `source`; a parent alias path such as
`on_update(button.label, ...)` is not a selector form. Alias-qualified paths
are used inside the template body for reads, setters, and bindings.

`KEY` is a compile-time 64-bit FNV-1a-style token derived from the field-name
literal. It is not a runtime registry or string lookup. A collision is an
explicit compile-time duplicate-implementation/associated-type error and is
never resolved silently.

### 2.2 Target capability boundary

`ControlTemplate<C>` accepts any valid non-`NativeControl` target satisfying
`C: ControlExt + 'static`. A property-free `template_view!` therefore works for
raw framework or class-managed targets such as `Control` and `ContentControl`.

Typed template-parent property paths are capability-gated:

- `<alias>.<property>` requires `TemplateProperty<KEY>`;
- `<alias>.set_<property>(...)` and two-way bindings require
  `WritableTemplateProperty<KEY>`.

Generated Control-derived `#[component]` types export these capabilities from
their effective property metadata. That metadata covers the target's own fields
and every property a generated component ancestor declares, whether the target
authors its own view, a typed template, or inherits an ordinary view. As in
WinUI, a derived control exposes its inherited properties to templates without
re-declaring or referencing them. A generated component that authors no
presentation of its own but derives from a generated Control is itself a
Control (a composition over its base), whether its base authors an ordinary
view or a typed template, and it bridges the same own and inherited properties.
An inherited property's read, write, and
change subscription delegate to the declaring ancestor's bridge, with no
duplicated storage. A subscription fires only for its own property. Properties
declared by raw framework/class-managed classes (for example `Control` or
`UIElement` properties) have no per-property change notification, so they are
bridged only for a target whose own view references them. "Control-derived" means that the target's
class chain carries the explicit `#[class(capabilities(template_properties))]`
declaration ([`macro_class_spec.md`](macro_class_spec.md) §3); the framework's
`Control` declares it, so every class inheriting `Control` has it. A class
outside such a chain receives no automatic bridge, whatever its name, and a
class inheriting the declaration receives the bridge once. An explicit
`template_view!` target keeps its bridge regardless. Raw framework/class-managed `ControlExt`
types are not required by this contract to export a template-property bridge;
the absence of that capability is a compile-time boundary, not a runtime
reflection or string-lookup fallback. PR #187 does not add class-wide reactive
property notifications or fake no-op subscriptions/setters.

Inside a `#[component]` declaration, the reserved pseudo-field
`template: template_view!(|alias: Self| { ... })` declares the component
type's default `ControlTemplate<Self>`. Component defaults must use `Self` as
their target; the alias is chosen explicitly by the author. It is not a
`#[prop]`, instance field, observable property, or runtime setter.

```rust
#[elwindui::component(inherits ContentControl)]
struct CustomButton {
    #[prop(default = String::new())]
    label: String,

    template: template_view!(|button: Self| {
        Border {
            TextBlock { text: button.label }
        }
    }),
}
```

A `template_view!` body (component default or standalone) holds only the
visual tree. Top-level settings before its root element — `key: value`,
`<-`/`<=>` bindings, `on_*` handlers, attached properties, and `#[shortcut]` —
are a compile error. A setting meant for the root element is written inside
that element. A setting meant for the Control itself is declared in the
component's reserved `control: view! { .. }` pseudo-field (WinUI: the
Control's own behavior is declared on the Control, never inside its template):

```rust
#[elwindui::component(inherits ContentControl)]
struct CustomCheckBox {
    #[prop(default = false)]
    is_checked: bool,

    control: view! {
        tab_stop: true
        #[shortcut("Ctrl+D")]
        on_tapped: |e| { is_checked = !is_checked }
    },

    template: template_view!(|check_box: Self| {
        HorizontalLayout { TextBlock { text: "check" } }
    }),
}
```

`control:` contains top-level settings only, with the same syntax and
semantics as the top-level settings of `body: view!`; elements, `let`,
`if`/`match`/`for`, and lifecycle blocks are compile errors. It is applied to
the Control itself at construction, independently of template selection and
application: it holds before the template is applied and after an Environment
override replaces the template. The Control is therefore its single focus
target, and programmatic focus and Tab traversal deliver the same
got-focus/lost-focus. Settings apply base `control:` first, then the derived
component's `control:`, then the use site, the later value winning. A setting
that reads a field follows that field: a later change of the field re-applies
it, replacing a use-site value set at construction. `control:`
requires the component's own `template:`; a `body:` component writes these
settings at the top level of `body`, and a component without its own template
sets them where it is used. Only a field named `control` whose type is a
`view!` invocation is reserved; an ordinary field named `control` is a
property.

`body: view!` remains ordinary component composition. A component may declare
only one authored presentation slot: `body` or `template`, never both.
Control-derived authored chrome must use `template`; using `body` on a
Control-derived component is rejected with migration guidance. Layout-derived
ordinary components continue to use `body`.

## 3. Content independence

The template declaration and caller content are independent:

```rust
CustomButton {
    label: "OK"
    TextBlock { text: "logical content" }
}
```

The template subtree is the visual root. The bare caller child is lowered by
the effective `#[content(...)]` metadata and, for `ContentControl`, becomes its
single logical `content`. It never becomes the template root and is never
lowered through the template declaration.

Dynamic template children use the same effective content-shape rule. A scalar
content destination requires one active element and replaces that value through
its content setter; a collection destination is reconciled through the
effective collection surface and `DynamicChildSlot`. `Layout` is only one
collection-content implementation, not a special template host category, and
non-`Layout` controls may provide either shape through their `#[content(...)]`
metadata.

For a generated component that directly declares a `Vec<Rc<T>>` content field,
the generated dynamic-child host batches the raw collection operations and
publishes one completed `children` property change after the slot is coherent.
That notification follows the same computed-property, observer, and template
resynchronization path as the component's normal setter. Inherited generated
`Vec<Rc<T>>` content does not acquire a forwarding host in merged PR #192; dynamic
reconciliation for that shape is a compile-time boundary and does not use a
fake setter or no-op subscription. Framework-class reactive collection support
is deferred to [follow-up Issue #194](https://github.com/puchinya/elwindui/issues/194).

## 4. Core API and Environment lookup

The existing typed values remain:

```rust
pub struct ControlTemplate<C: ControlExt + 'static> { /* private factory */ }

pub struct ControlTemplateContext<C: ControlExt + 'static> {
    pub control: Rc<C>,
    pub environment: EnvironmentContext,
}
```

The framework provides a generic typed Environment slot equivalent to
`ControlTemplateEnvironment<C>` with value
`Option<ControlTemplate<C>>`, keyed by `TypeId` and not by a string.

```rust
impl EnvironmentContext {
    pub fn set_control_template<C: ControlExt + 'static>(
        &self,
        template: Option<ControlTemplate<C>>,
    );

    #[doc(hidden)]
    pub fn __control_template<C: ControlExt + 'static>(
        &self,
    ) -> Option<ControlTemplate<C>>;
}
```

`Some` overrides the component default at that exact context. `None` is an
explicit entry that shadows an ancestor value and selects the component
default; it does not remove the local entry. Lookup is exact target type:
`ControlTemplate<Base>` does not satisfy `ControlTemplate<Derived>`. This
matches WinUI implicit styles, which are keyed by the exact type.

A generated Control that declares no default template of its own inherits the
nearest generated ancestor's component-declared default template, as WinUI
derived controls inherit their base's default style. The inherited template is
the ancestor's template body instantiated for the derived target type: every
parent access goes through the derived target's own (delegated)
`TemplateProperty`/`WritableTemplateProperty` bridges, so reads, writes,
bindings, and resynchronization act on the derived instance. Only a default
template whose body reaches the parent alias solely as `<alias>.<property>`
reads and `<alias>.set_<property>(...)` writes can be inherited. If the nearest
ancestor's template uses the alias in any other way (a method call, or the
alias as a value), deriving a template-less control from it is a compile-time
error that asks the derived component to declare its own template. The
classification is deliberately conservative: a call to an `Ext`-trait method,
which would compile for the derived type, also makes a template
non-inheritable (widening is tracked by
[#378](https://github.com/puchinya/elwindui/issues/378)). Unlike WinUI, where
template logic lives in the control class and is inherited with it, logic that
needs the concrete parent type belongs in the class (for example
`on_apply_template`) for the template to stay inheritable
([#379](https://github.com/puchinya/elwindui/issues/379)). A derived component
that declares its own template is unaffected by the base's classification. A raw
framework/class-managed class has no component default template to inherit.

Selection is evaluated when the control first successfully applies its
template, either through explicit `UIElement::apply_template()` or through a
participating `measure()` call. A control that is not mounted, has no provider,
or has already started or completed application does not apply a template.

Selection order at that first application is:

1. effective Environment `ControlTemplateEnvironment<Self>` containing `Some`;
2. otherwise the component-declared default template;
3. otherwise the nearest generated ancestor's default template, instantiated
   for `Self`.

The selected factory receives the effective Environment. If an Environment
override wins, the default factory is not executed.

`UIElement::apply_template() -> bool` is a virtual class method whose default
implementation returns `false`; `Control` overrides it with the Core-owned
template state machine. It returns `true` only when that call performs
the first successful application. It returns `false` before mount, when no
typed provider exists, while application is reentrant, after a successful
application, or after a terminal application failure. A participating
`measure()` implicitly performs the same application before measuring the
control's template root; a non-participating (for example, collapsed) measure
does not realize the template. Non-Control elements retain the default
`false` implementation and have no template state.

## 5. Lifecycle and ownership

Mounting establishes the effective Environment and typed provider before
template selection. Template realization is lazy and the lifecycle is:

```text
logical construction
 -> effective Environment
 -> typed provider installation
 -> target wiring and on_mount
 -> template remains Unapplied
 -> first explicit apply_template() or participating measure()
 -> __prepare_template_presentation()
 -> select Environment template or component default
 -> build ControlTemplateContext<Self>
 -> __set_template_root(root)
 -> mount/wire template subtree
 -> on_apply_template
```

`Control` retains one private template-root store and
`ContentControl::__prepare_template_presentation()` remains the virtual hook.
No second root store or hidden body-presentation protocol exists. `on_mount`
may complete while the template root is absent; code that requires the
realized template uses `on_apply_template` or explicit `apply_template()`.
`on_apply_template` is an ordinary overridable method, runs exactly once after
the root is installed and its attachment-triggered mount hooks have completed,
and is not a DSL lifecycle block. Its panic does not undo the committed root
or make application retryable. A panic before root commit is terminal for that
control instance.

Environment template selection can observe a value changed after mount but
before first application. After successful application, later Environment
changes do not replace the root or rerun the factory.

For a Window host-composition component, `Window::new()` remains in the
`Created` state until the first `show()`. Generated `#[id]` child accessors are
therefore unavailable before that mount. Pre-mount logical content is supplied
through the initial construction/content path (for example, a constructor
Param forwarded to the target's `content:` field), so the target owns the
content before its template is selected; application code must not bypass this
lifecycle by reading a child accessor before `show()`.

## 6. ContentControl and ContentPresenter

Raw `ContentControl` direct mode remains compatible: logical content is also a
direct Visual child. Template mode removes that direct Visual edge while
preserving logical ownership. A template may contain zero or one static
`ContentPresenter`:

- zero: logical content remains owned by the target but is not displayed;
- one: the presenter owns the Visual edge while the logical parent remains the
  target.

Multiple presenters and presenters inside `if`/`match`/`for` regions are
compile-time errors. Content replacement detaches the old logical/Visual edge
before attaching the new one, and pre-mount content survives the transition.

## 7. Reusable templates

Named reusable templates are ordinary Rust functions. There is no dedicated
template declaration attribute or marker struct API:

```rust
pub fn compact_button_template() -> ControlTemplate<CustomButton> {
    template_view!(|button: CustomButton| {
        Border {
            TextBlock { text: button.label }
        }
    })
}
```

The function may be called wherever a `ControlTemplate<CustomButton>` value is
needed, including `EnvironmentContext::set_control_template`.

## 8. Removed and forbidden forms

- `#[component_body_presentation]` and `@component_body_presentation`;
- per-control Environment Keys used only for template selection;
- `#[component(template = key)]`;
- instance-level template properties or runtime re-template;
- base-type fallback/covariance;
- TemplatePart, VisualStateManager, triggers, styles, reflection, string
  lookup, `Any` target erasure, and NativeControl templates.

Legacy `#[component(template = key)]` produces a migration diagnostic directing
authors to `template: template_view!(|alias: Self| { ... })` and
`EnvironmentContext::set_control_template::<Target>(...)`. A standalone
template must use a concrete target in the same header; `Self` is invalid
outside a component default.
