# Observable reference design

Related specification: [`../../specs/dsl_spec.md`](../../specs/dsl_spec.md) §3 (store), §4
(`#[environment]`), §5 (`if let` / `match` bindings), §9 (owner paths, propagation), §13 rules
12–13; [`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md) §2.
Related designs: [`codegen_design.md`](codegen_design.md),
[`../runtime/state_management_design.md`](../runtime/state_management_design.md).

This document describes how `elwindui-codegen` lowers Observable owner paths (Issue #138). It does
not redefine the public contract.

## 1. Goals and boundary

- One dependency model for every way a view reaches an Observable: `#[bindable]` fields, store
  singletons, `#[environment]` values, `if let` / `match` bindings and `for` items, with arbitrarily
  nested and optional-chained property paths.
- Dependencies stay **static**: codegen knows, for every attribute and dynamic-region subject,
  exactly which `(owner node, property)` pairs it reads. There is no runtime access tracking.
- One notification mechanism: `ObservableExt::subscribe_property_changed` / `Subscription` and the
  generated string-keyed `__resync_<owner>(property)` methods. No per-source reactive engine.
- Codegen never assumes it can see every type. Checks that need a type declared in another crate
  are delegated to rustc through the shape of the generated code (trait bounds, getter/setter
  calls).

## 2. Representation

`crate::owner_path::OwnerPath` = root + segments:

- root: `Name(ident)` (decided later against the component) or `Store(type path)`;
- segment: property name + `optional` (the source wrote `?` after it).

Dotted DSL paths (`ViewExpr::Path`) are converted on demand (`OwnerPath::from_dotted`). Inside a Rust
expression (`ViewExpr::Expr`) the parser replaces every **maximal** owner chain — `ident(.field)+`
or `TypePath::instance()(.field)+`, with `?` between fields — by a marker macro
`__elwindui_owner_path!(name vm . document ? . title)` (`lower_owner_paths`). The marker keeps the
chain one unit for validation, dependency analysis and emission. The outer expression is left
untouched (`vm.document?.title.unwrap_or_default()` keeps `.unwrap_or_default()`), as are `format!`
argument structure and every other macro's tokens.

A marker whose root is not an owner at emission time (a closure parameter, a local, an ordinary
field) is emitted as the original Rust field access and analyzed like any other expression.

A dotted path is handled by this machinery when it has three or more segments, or two segments
rooted at an `#[environment]` field. Two-segment `#[bindable]` paths keep the pre-existing code path
(`emit_path_get`), which produces identical tokens.

## 3. Owner graph

`codegen::OwnerGraph` is built per generated view from every non-`once!` attribute (including TwoWay
targets) and every `if` / `match` / `for` subject. Resolving a path yields a chain of owner nodes:
segment *i* is owned by node *i*, and every non-final segment introduces a nested node named
`<parent>__<segment>`.

| Node kind | Identity | Subscription owner |
|---|---|---|
| `Bindable` | fixed at construction | pre-existing `subscribe_stmts` → `__property_changed_subscriptions` |
| `Store` (`__store_<path>`) | process-wide | one subscription → `__property_changed_subscriptions` |
| `Environment` | effective Environment cell value | `OwnerSlot` |
| `Nested` | the parent's property value | `OwnerSlot` |

The dependency set of a path is every `(node, segment)` along its chain. Consequently an attribute
reading `vm.document.title` is re-evaluated by both `__resync_vm("document")` and
`__resync_vm__document("title")`, and no attribute is re-evaluated for an unrelated property.

Reads always evaluate the chain from its root (`self.vm.document().title()`); slots only own
subscriptions. An optional chain is emitted as `(|| -> Option<_> { Some(root.a()?.b()) })()`.

## 4. Replaceable owners: `OwnerSlot`

`elwindui_core::reactive::OwnerSlot` (`#[doc(hidden)]`) holds the currently bound `Rc` (so its
address cannot be reused while compared), one `Subscription`, and a generation counter exposed as
`OwnerSlotToken`.

Per slot node a generated component has `__owner_slot_<node>`, a dispatcher
`__owner_dispatch_<node>` (installed at subscribe time, capturing only the weak wiring handle), and
`__rebind_<node>(&self, resync: bool)`:

1. evaluate the node's owner as `Option<Rc<_>>` from the root;
2. `OwnerSlot::rebind`: same pointer → no-op. Otherwise advance the generation, drop the old
   subscription (outside any `RefCell` borrow), bind the new owner and subscribe through the
   `ItemObservation` autoref (non-`ObservableExt` owners get no subscription);
3. on change, rebind the node's children, and when `resync` re-run `__resync_<node>(p)` for every
   property `p` read through it.

The dispatcher ignores a notification whose token is no longer current, so a notification racing a
switch never reaches the view. Triggers:

- parent property change: the parent's `__resync_<parent>(segment)` arm calls
  `__rebind_<child>(false)` before re-evaluating (the arm already re-evaluates every dependent);
- Environment change: the field's existing Key-cell subscription calls `recompute_<field>()` then
  `__rebind_<field>(true)`;
- mount: dispatchers are installed and every slot node whose parent has no slot is bound (binding
  cascades);
- unmount: dispatchers are dropped and every slot is cleared, alongside the existing subscription
  clear.

No strong reference points from an Observable to a view: subscriptions capture the weak wiring
handle. The view strongly owns slots, which own the observed `Rc`s.

## 5. Stores

`#[elwindui::store]` additionally implements `elwindui_core::reactive::StoreInstance`. A store root
is emitted as `<Path as elwindui::core::reactive::StoreInstance>::instance()`, so a non-store type is
rejected by rustc regardless of crate, alias or `use`. Store identity never changes, so a store node
needs no slot.

## 6. TwoWay

An owner-path TwoWay target writes through `owner_chain_evaluated_now.set_<last>(value)` in the
widget→model callback; no extra resync is issued (the setter's own notification drives the
model→widget direction). Optional chains are not valid targets (validation, §13 rule 12).

## 7. Validation

`validate::check_owner_path` implements rule 12 for owner paths whose types are visible in the
symbol table: unknown property, store-ness of a store root, read-only targets
(`Computed` / `AsyncComputed`), and intermediate type shape (`Rc<U>` without `?`, `Option<Rc<U>>`
with `?`). The first type it cannot see ends the check; rustc then type-checks the generated getter
and setter calls. Owner-path markers and method chains on them are accepted as statically analyzable
view expressions.

## 8. `if let` / `match` bindings

The parser desugars `if let Some(name) = subject { A } else { B }` into
`match subject { Some(name) => { A }, _ => { B } }`, so one mechanism serves both.

- A binding (`codegen::BindingInfo`: subject + single-field tuple pattern) is an owner root of kind
  `Binding`, node `__bind_<name>`. Bindings are addressed by name, hence unique per view.
- Every read re-matches the subject (`match subject { Some(name) => name, _ => return default }`), so
  closures and TwoWay writes always act on the current value. The `return` is confined by
  `guard_binding_reads`: each resync attribute is collected in a `BindingGuardSink` and wrapped in an
  immediately invoked closure when it reads a binding, so an unbound arm skips only those statements.
- Eager construction omits binding-reading attributes (`binding_free_node`); the binding's initial
  rebind (`__rebind___bind_<name>(true)`, at subscribe time) sets them.
- The binding slot is rebound at the start of `__refresh_dynamic_regions` (every subject change
  refreshes its region). `BindingValue` autoref binds an `Rc` payload by identity and observes it;
  a plain payload has no identity. A rebind requested while a pass is running (its own resync
  refreshing the region) is recorded by `OwnerSlot::begin_rebind` and the pass repeats; on a
  repeated pass a plain payload counts as changed only on a transition to or from an owner, so the
  pass terminates while a real subject change is still applied.
- Identity is structural: the arm stays while the variant stays. Before planning,
  `isolate_binding_receivers` replaces every element receiving a binding as a fixed
  `#[bindable]`/`#[param]` input — at any depth of the arm — with a single-arm region on the same
  subject and pattern, so the receiver is a lazily materialized leaf of its own. The binding's rebind
  drops that leaf's cache on an identity change and the region refresh rebuilds it (unmounting the
  old one); enclosing layouts and siblings keep their identity.
  - A receiver is materialized in place with its whole subtree as one **receiver unit**
    (`lazy_branch_plan`; Issue #360 made the literal elements of every `if`/`match` branch such a unit, whatever their siblings are): the
    receiver itself is the element its parent holds,
    so layout attributes, attached properties (`Grid::row`/`Grid::column`), modifiers and the
    content destination keep their meaning, and no wrapper element exists. Every element of the
    unit has its own lazy cache, so it is re-synchronized like any lazy leaf; on rebuild every cache
    of the unit is dropped (its nested regions' branches and inner receiver units included).
  - Dynamic regions inside the subtree stay markers of the unit. Their slots and one cell per host
    element (the cached element they were last refreshed against) are stored beside the view's own
    slots — component fields, or template-local bindings (`receiver_unit_storage`). After the
    view's own regions, every refresh walks each unit host (`emit_receiver_unit_refreshes`, outer
    units first): when the cached host is a different element than last time (the receiver was
    rebuilt or went away), every region of that host is first released from the old element
    through its own slot, then every region is built into the new one. Releasing all regions
    before building any keeps each region's insertion point correct, since it counts the current
    spans of its preceding siblings. An unmaterialized host is skipped.
  - A `let` reference among the subtree's element children is planned as a one-child region
    (`desugar_receiver_refs`), so the single `let` instance keeps its identity and accessor: the
    old host releases it before the new receiver takes it. A host whose content may be scalar
    gives it back by showing an empty placeholder.
  - Only genuine fixed inputs (`#[bindable]`/`#[param]` of a type known here) make an element a
    receiver; an ordinary mutable `#[prop]` fed by a binding is updated in place. For a type not
    known here, passing the bound value itself counts.
  - Inside an `EnvironmentScope` the region stays lazy like any other; the leaf restores the
    scope's retained `EnvironmentContext` before mounting.
  - Under a single-content parent the region's other arm holds a UI-less placeholder.
  - A component-default ControlTemplate's body is isolated by `lower_template_body` only.
- `OwnerSlot::rebind` commits the new binding before releasing the old subscription and owner; a
  re-entrant rebind/clear during those releases or during `subscribe` wins (the most recently started
  call), and the outer call leaves the slot as the nested call left it. `begin_rebind` records a
  re-entered request and the generated pass repeats, so no subject change is dropped.

## 9. Other lowering contexts

- **`for` items:** a closure-parameter root is `OwnerNodeKind::Item`. Attributes reading a nested
  item chain get a per-item observer (`for_item_nested_observer`): one `OwnerSlot` per intermediate
  owner, a refresh closure that re-evaluates every level from the item, rebinds the slots and
  re-applies the attribute, triggered by the item and by every slot owner. It is owned by the item's
  `DynamicChild` (`__dynamic_item_subscriptions`); listeners reach the refresh weakly.
- **Deferred views:** the hidden component resolves a non-bindable reactive field of the source
  component through the implicit weak owner (`counter.count` → `__view_owner.counter.count`), so the
  source's own property notification rebinds it like a nested owner. Store and bindable roots work
  as in any view.
- **Opaque macros:** `owner_path::rewrite_owner_paths_in_tokens` finds owner-path token sequences in
  the macro arguments; dependency analysis treats them like markers, and the rewriter replaces each
  resolved one with its read (other tokens untouched).
- **Replaceable ControlTemplates:** a templated parent property is a root of kind
  `TemplateParent` (read through the existing `TemplateProperty` bridge; a property that is itself
  `Option<Rc<U>>` may be optional-chained, `OwnerPath::root_optional` for the bare default-template form). `template_owner_observers`
  gives every template instance one `OwnerSlot` per owner node, rebound by
  `__elwindui_owner_rebind` (identity-checked through `BindingValue`; lazy arm leaves that receive a
  re-bound binding as a fixed input are dropped). A notification for a property the template reads
  calls the template's ordinary refresh, which starts by rebinding. Everything is held by the
  instance's `__subscriptions` and released by its unmount hook; the core `TemplateProperty`
  contract is unchanged.

## 10. Alternatives rejected

- **Runtime access tracking (SwiftUI Observation):** contradicts the static dependency model and
  the partial-update guarantees.
- **`TypeName.field` store syntax:** introduces a type-name dot-access exception and would need a
  type-name heuristic.
- **A store-specific `#[store]` field attribute:** duplicates the bindable concept and gives the
  singleton a per-component identity it does not have.
- **Caching the current owner for reads:** would let a read observe a stale owner between a change
  and its notification; reading from the root is always consistent.
