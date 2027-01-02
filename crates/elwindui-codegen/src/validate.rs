//! A narrow slice of the ~24 static verification rules in docs/specs/dsl_spec.md §13 — only the
//! ones reachable by the constructs the notepad example actually uses. See
//! docs/specs/dsl_spec.md for the normative validation rules.

use crate::ast::{
    AssignmentKind, Attr, ChildEntry, ClosureBody, ComponentDef, ElementNode, FieldDef, FieldKind,
    Item, Module, ViewAttribute, ViewExpr, ViewModifier,
};
use crate::codegen::{self, SymbolTable, strip_option, strip_rc_wrapper, strip_weak_wrapper};
use crate::free_names;
use crate::type_resolution::{
    CollectionIdentity, ResolutionContext, ResolvedTypeRef, resolve_collection,
    resolve_type_ref_info, resolve_view_expr_type,
};
use std::collections::{HashMap, HashSet};
use syn::visit::Visit;

/// PR #169 review remediation (A1, round 2): whether a [`ValidationDiagnostic`] is decidable from
/// the current component's own module alone (`ItemLocal`) or its presence/absence depends on
/// same-crate sibling module data being available (`RegistryDependent`) — see
/// `docs/design/tools/codegen_design.md` §3.2a's item-local/registry-dependent split. Under
/// rust-analyzer, only `RegistryDependent` diagnostics may be suppressed (routed to a
/// `cfg(not(rust_analyzer))`-gated real error instead of an unconditional one) — `ItemLocal`
/// diagnostics are a genuine mistake decidable without any registry, so they must remain an
/// unconditional diagnostic on both rust-analyzer and real `rustc`.
///
/// Round 2 of the review replaced an earlier behavioral (run-`validate`-twice-and-diff-messages)
/// classifier with this: every validation rule now chooses its own dependency at the exact point
/// it emits a diagnostic, via [`ValidationErrors::item_local`]/[`ValidationErrors::registry_dependent`]
/// below — structural metadata attached at the source, never inferred from message text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValidationDependency {
    ItemLocal,
    RegistryDependent,
}

#[derive(Debug, Clone)]
pub(crate) struct ValidationDiagnostic {
    pub dependency: ValidationDependency,
    pub message: String,
}

/// The single diagnostic sink every validation helper in this file writes through — replaces the
/// former bare `&mut Vec<String>` so that every call site is forced to choose
/// [`ValidationDependency::ItemLocal`] or [`ValidationDependency::RegistryDependent`] explicitly,
/// rather than leaving dependency to be inferred after the fact.
struct ValidationErrors {
    diagnostics: Vec<ValidationDiagnostic>,
}

impl ValidationErrors {
    fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
        }
    }

    /// A diagnostic decidable from the current item alone (the current `ComponentDef`'s own
    /// fields, the current `ViewExpr`/`ElementNode` structure, current-item attribute syntax, ...)
    /// — no same-crate sibling/registry data was consulted to produce it.
    fn item_local(&mut self, message: impl Into<String>) {
        self.diagnostics.push(ValidationDiagnostic {
            dependency: ValidationDependency::ItemLocal,
            message: message.into(),
        });
    }

    /// A diagnostic whose correctness depends on same-crate sibling module data (a `SymbolTable`
    /// lookup, a sibling `#[elwindui::viewmodel]`/`#[elwindui::dsl_enum]`'s own fields/variants, ...)
    /// that may be legitimately absent under rust-analyzer's own incomplete expansion order even
    /// when the source is correctly ordered.
    fn registry_dependent(&mut self, message: impl Into<String>) {
        self.diagnostics.push(ValidationDiagnostic {
            dependency: ValidationDependency::RegistryDependent,
            message: message.into(),
        });
    }
}

/// Compatibility projection of [`validate_classified`] — every existing (pre-#169) caller that
/// only needs the combined message list, not per-diagnostic dependency, keeps working unchanged.
/// Contains no validation logic of its own.
pub fn validate(modules: &[Module]) -> Result<(), Vec<String>> {
    let diagnostics = validate_classified(modules);
    if diagnostics.is_empty() {
        Ok(())
    } else {
        Err(diagnostics.into_iter().map(|d| d.message).collect())
    }
}

/// The real validation entry point (PR #169 review remediation, A1, round 2) — a single traversal
/// producing classified [`ValidationDiagnostic`]s directly, via the [`ValidationErrors`] sink every
/// helper below writes through. `lib.rs`'s Component generators call this directly so they can
/// route an `ItemLocal` diagnostic to an unconditional error and a `RegistryDependent` one to a
/// `cfg(not(rust_analyzer))`-gated error, independently, even when both occur in the same pass.
pub(crate) fn validate_classified(modules: &[Module]) -> Vec<ValidationDiagnostic> {
    let mut errors = ValidationErrors::new();
    let enum_variants: HashMap<String, HashSet<String>> = modules
        .iter()
        .flat_map(|module| &module.items)
        .filter_map(|item| match item {
            Item::Enum(def) => Some((
                def.name.clone(),
                def.variants.iter().cloned().collect::<HashSet<_>>(),
            )),
            _ => None,
        })
        .collect();

    // The same real-path-aware resolver `codegen.rs` uses for code generation, reused here so
    // `vm.field` and other qualified paths are checked against exactly what's actually in
    // scope for the referencing module (locally defined, or brought in via `use` — §12) rather
    // than against every `component`/`viewmodel` in the whole compilation unit regardless of
    // whether it was ever imported.
    let table = codegen::build_symbol_table(modules);

    // Bare names of every `component`/`viewmodel` anywhere in the compilation unit (including ones
    // from `compile_dir_with_extra_viewmodels`'s Rust-side `extra_modules` — see
    // `attr_frontend::viewmodel_defs_from_rs_file`). Used only to tell whether a field's type is
    // *meant* to reference one of them (as opposed to a plain `String`/`i32`/etc. — see
    // `find_vm_fields`) before checking whether that reference actually resolves through `table`;
    // a name that looks like a reference but doesn't resolve is reported as an unresolved
    // reference (missing `use`), matching Rust's own "cannot find type" behavior.
    let known_type_names: HashSet<&str> = modules
        .iter()
        .flat_map(|m| &m.items)
        .filter_map(|item| match item {
            Item::Component(c) => Some(c.name.as_str()),
            Item::ViewModel(v) => Some(v.name.as_str()),
            Item::Store(s) => Some(s.name.as_str()),
            Item::Enum(_) | Item::View(_) => None,
        })
        .collect();

    for module in modules {
        for item in &module.items {
            match item {
                Item::Component(c) => {
                    // `#[embedded]` claims this component is one of this crate's own test-only
                    // builtin shape declarations — reject it on anything parsed from a consumer's
                    // own source directory (`Module::is_builtin`, set only by
                    // `lib.rs::test_builtin_modules`, `#[cfg(test)]`). Not part of
                    // `docs/specs/dsl_spec.md`'s user-facing surface (`component_frontend.rs`, the
                    // real production frontend, doesn't even parse this attribute name) — this gate
                    // only ever fires for `parser.rs`'s test-only textual-DSL frontend.
                    if c.embedded && !module.is_builtin {
                        errors.item_local(format!(
                            "{}: #[embedded] can only be used on a component from elwindui-codegen's own \
                             BUILTIN_SHAPE_SOURCE, not a consumer's own source",
                            c.name
                        ));
                    }

                    // `#[text_style]` (docs/specs/dsl_spec.md 付録A, `ComponentDef::text_style`'s
                    // own doc comment) injects `TEXT_STYLE_FIELDS` (font_family/font_size/
                    // font_weight/font_style/font_stretch/character_spacing/foreground) — real
                    // Rust `TextStyleStorage` backing only exists on `elwindui-core`'s own hand-
                    // written classes (`Control`/`TextBlock`/each backend's `NativeControl`), so
                    // (mirroring `#[embedded]`/`#[native]` above) it only makes sense on this
                    // crate's own builtin shape declarations.
                    if c.text_style {
                        if !module.is_builtin {
                            errors.item_local(format!(
                                "{}: #[text_style] can only be used on a component from elwindui-codegen's \
                                 own BUILTIN_SHAPE_SOURCE, not a consumer's own source",
                                c.name
                            ));
                        }
                        // The injected fields are prepended ahead of the component's own
                        // hand-written ones (`parser.rs`'s `component` branch), so a same-named own
                        // field appears *twice* in `c.fields` instead of being silently shadowed —
                        // reported here rather than left for a confusing duplicate-setter error
                        // downstream.
                        let mut seen: HashSet<&str> = HashSet::new();
                        for f in &c.fields {
                            if crate::text_style::is_text_style_field_name(&f.name)
                                && !seen.insert(f.name.as_str())
                            {
                                errors.item_local(format!(
                                    "{}: #[text_style] already declares `{}` — remove this component's own \
                                     field with the same name",
                                    c.name, f.name
                                ));
                            }
                        }
                    }

                    // `#[native]` (`ComponentDef::native`'s doc comment — not part of
                    // `docs/specs/dsl_spec.md`'s user-facing surface, same as `#[embedded]` above)
                    // marks a base-less, `view`-less leaf whose real implementation is
                    // hand-written per backend crate — `Window` is the motivating case (WinUI3's
                    // `Window` has no meaningful `Control`-family ancestor, unlike `Button`/
                    // `TextArea`/... which share `inherits NativeControl`). All three misuses below
                    // mirror the reasoning `#[embedded]` already applies, plus the two invariants
                    // `resolve_is_native`'s `#[native]` fallback assumes (no `base`, no own `view`).
                    if c.native {
                        if !module.is_builtin {
                            errors.item_local(format!(
                                "{}: #[native] can only be used on a component from elwindui-codegen's own \
                                 BUILTIN_SHAPE_SOURCE, not a consumer's own source",
                                c.name
                            ));
                        }
                        if c.base.is_some() {
                            errors.item_local(format!(
                                "{}: #[native] components must have no `inherits` base — it marks a leaf \
                                 with no meaningful inheritance ancestor at all (e.g. WinUI3's `Window : \
                                 Object`); use `inherits NativeControl` instead if `{}` does share a real \
                                 native-leaf family",
                                c.name, c.name
                            ));
                        }
                        let has_own_view = module
                            .items
                            .iter()
                            .any(|item| matches!(item, Item::View(v) if v.target == c.name));
                        if has_own_view {
                            errors.item_local(format!(
                                "{}: #[native] components must have no `view` of its own — each backend \
                                 crate hand-writes the real Rust implementation directly",
                                c.name
                            ));
                        }
                    }

                    // `body: view! { .. }` requires `inherits <Base>` (docs/specs/dsl_spec.md §3):
                    // `view!`'s top-level attribute assignments write into the inherited base's own
                    // fields (or bind them, for `<=>`), and a bare nested child element binds into
                    // the base's `#[content(field_name)]`-designated property — with no `inherits`
                    // base, neither has anywhere to go. Left unchecked, a base-less component with
                    // its own `view!` still reaches `codegen.rs`'s non-composed path, which always
                    // tags `component_property_api`'s methods `#[inherent]` (`codegen::mark_inherent`,
                    // meaningful only inside an `#[elwindui::class]`-wrapped `impl`) — surfacing as a
                    // baffling `cannot find attribute 'inherent' in this scope` from `rustc` on the
                    // plain, unwrapped `impl` this path emits, instead of a real diagnostic here
                    // (Issue #68 bug 1).
                    if c.base.is_none() {
                        let has_own_view = module
                            .items
                            .iter()
                            .any(|item| matches!(item, Item::View(v) if v.target == c.name));
                        if has_own_view {
                            errors.item_local(format!(
                                "{}: a component with a `body: view! {{ .. }}` field must declare \
                                 `inherits <Base>` — `view!`'s top-level attributes write into the \
                                 base's own fields and its bare child elements bind into the base's \
                                 `#[content(field_name)]` property, so there is no destination \
                                 without a base",
                                c.name
                            ));
                        }
                    }

                    // `#[content(field_name)]` (docs/specs/dsl_spec.md 付録A, WinUI3's
                    // `ContentPropertyAttribute` equivalent, `ComponentDef::content_field`'s doc
                    // comment) must actually name one of this component's own effective fields
                    // (`codegen::resolve_effective_fields` — includes inherited ones, matching how
                    // `build_component_args` looks the name up against `info.param_fields`, itself
                    // built from the same effective list) — a typo'd name would otherwise silently
                    // mean "no field ever claims a bare nested child", caught only at codegen time
                    // (or not at all, if the component happens to never receive one).
                    // PR #169 review remediation, round 3 (A1/AD-R3-1): whether the missing-field
                    // verdict below is decidable from `c` alone or genuinely needs same-crate
                    // sibling data is classified structurally by `codegen::content_field_knowledge`
                    // first — a base-less component (or one whose base isn't a locally-visible
                    // `ComponentDef`) never touches `modules` to decide this, so a typo there stays
                    // `ItemLocal` regardless of `resolve_effective_fields` being a general-purpose,
                    // registry-capable helper in other cases.
                    if let Some(name) = &c.content_field {
                        match codegen::content_field_knowledge(module, c, name, modules) {
                            codegen::ContentFieldKnowledge::KnownPresent => {}
                            codegen::ContentFieldKnowledge::KnownMissingItemLocal => {
                                errors.item_local(format!(
                                    "{}: #[content({name})] names a field that doesn't exist on `{}`",
                                    c.name, c.name
                                ));
                            }
                            codegen::ContentFieldKnowledge::NeedsSameCrateRegistry => {
                                let effective_fields =
                                    codegen::resolve_effective_fields(module, c, modules);
                                if !effective_fields.iter().any(|f| &f.name == name) {
                                    errors.registry_dependent(format!(
                                        "{}: #[content({name})] names a field that doesn't exist on `{}`",
                                        c.name, c.name
                                    ));
                                }
                            }
                        }
                    }

                    for f in &c.fields {
                        if f.kind == FieldKind::State && f.initializer.is_none() {
                            errors.item_local(format!(
                                "{}.{}: #[state] field needs `default = expr`",
                                c.name, f.name
                            ));
                        }
                        // dsl_spec.md §13 rule 20: `#[async_computed]` may only attach to a
                        // `viewmodel`/`store` field — async state belongs in the VM/Model layer,
                        // never a plain `component` prop (docs/design/runtime/state_management_design.md
                        // "Async work").
                        if f.kind == FieldKind::AsyncComputed {
                            errors.item_local(format!(
                                "{}.{}: #[async_computed] may only attach to a viewmodel/store \
                                 field, not a component prop",
                                c.name, f.name
                            ));
                        }
                        if f.kind == FieldKind::State && !f.attrs.is_empty() {
                            errors.item_local(format!(
                                "{}.{}: #[state] cannot be combined with other field attributes",
                                c.name, f.name
                            ));
                        }
                        // `#[attached]` (§4) declares a property other elements set on
                        // *themselves* via `Owner::field: value` — it needs a default value for
                        // whichever of them never set it explicitly (see `check_attached_properties`).
                        if f.kind == FieldKind::Attached && f.initializer.is_none() {
                            errors.item_local(format!(
                                "{}.{}: #[attached] field needs a default value (e.g. `= 0`)",
                                c.name, f.name
                            ));
                        }
                        // `#[environment(name)]` (§4) must reference a Key registered by a
                        // same-crate `#[elwindui::environment_key]` declaration (dsl_spec.md §13
                        // rule 34) — same declaration-order requirement as every other same-crate
                        // registry in this file (`component_frontend::
                        // lookup_same_crate_environment_key`).
                        if f.kind == FieldKind::Environment {
                            let (key_name, crate_prefix) = f
                                .attrs
                                .iter()
                                .find_map(|a| match a {
                                    Attr::Environment(name, prefix) => {
                                        Some((name.as_str(), prefix.as_deref()))
                                    }
                                    _ => None,
                                })
                                .expect(
                                    "internal: FieldKind::Environment field must carry \
                                     Attr::Environment(name, prefix)",
                                );
                            // Qualified cross-crate form (`some_crate::name`, Issue #129) has no
                            // same-crate registry to check here — a proc-macro cannot see whether
                            // another crate exports a given macro name before real compilation
                            // runs, so this is left to `rustc`'s own "cannot find macro" error at
                            // the generated `environment_key_type` call site instead (see that
                            // function's own doc comment).
                            if crate_prefix.is_none()
                                && crate::component_frontend::lookup_environment_key(key_name)
                                    .is_none()
                            {
                                errors.registry_dependent(format!(
                                    "{}.{}: #[environment({key_name})] references an Environment \
                                     Key that isn't declared by any \
                                     #[elwindui::environment_key(name = {key_name}, ..)] earlier \
                                     in this crate",
                                    c.name, f.name
                                ));
                            }
                        }
                        // `#[bindable]` (`ast::Attr::Bindable`'s own doc comment) wires an
                        // auto-refreshing `PropertyChanged` subscription via
                        // `elwindui::core::reactive::ObservableExt`, whose generated call
                        // dereferences the field through an `Rc` (every `viewmodel` is always
                        // `Rc`-allocated) — this only checks the field's *spelled* type looks
                        // `Rc`-wrapped; it can't check that the type actually implements
                        // `ObservableExt` (that's real `rustc` type-checking on the generated
                        // code, not something elwindui-codegen's own static analysis can see).
                        if f.attrs.iter().any(|a| matches!(a, Attr::Bindable))
                            && strip_rc_wrapper(&f.ty) == f.ty.trim()
                        {
                            errors.item_local(format!(
                                "{}.{}: #[bindable] field must be `Rc<..>`-wrapped, found `{}`",
                                c.name, f.name, f.ty
                            ));
                        }
                        // `#[bindable]` is meant exclusively for viewmodel injection (§7.2 — "the
                        // standard form for viewmodel injection, unify the whole project around
                        // this shape"). When the field's (Rc-stripped) type happens to be
                        // resolvable from this module — same-directory DSL modules and
                        // `compile_dir_with_extra_viewmodels`'s Rust-side viewmodels both commonly
                        // are — check it actually names a `viewmodel`, catching a `#[bindable]`
                        // mistakenly put on a plain `component` field early. When it's *not*
                        // resolvable (e.g. a `#[elwindui::component]`+`view!{..}` proc-macro
                        // referencing a viewmodel from a separate, unrelated macro expansion),
                        // this can't be checked at all — trust the marker, the same way
                        // `collection_uses_rc_identity` (`codegen.rs`) does for `for`-loop identity.
                        if f.attrs.iter().any(|a| matches!(a, Attr::Bindable)) {
                            let inner = strip_rc_wrapper(&f.ty);
                            if let Some(info) = table.resolve(module, inner) {
                                if !info.is_viewmodel {
                                    errors.registry_dependent(format!(
                                        "{}.{}: #[bindable] field's type `{}` isn't a `viewmodel` — \
                                         #[bindable] is only for injecting a viewmodel",
                                        c.name, f.name, inner
                                    ));
                                }
                            }
                        }
                    }

                    if let Some(base) = &c.base {
                        validate_inherits(module, c, base, modules, &table, &mut errors);
                        validate_field_overrides(module, c, base, &table, &mut errors);
                    }

                    if c.base.is_none() {
                        for field in &c.computed_overrides {
                            errors.item_local(format!(
                                "{}.{}: #[overrides] needs `inherits`; there is no ancestor whose \
                                 #[computed] field it could replace",
                                c.name, field.name
                            ));
                        }
                    }
                    // A base in another crate brings its view; rustc reports one that has none.
                    let subscribes = c.base.is_some()
                        || modules
                            .iter()
                            .flat_map(|m| &m.items)
                            .any(|item| matches!(item, Item::View(v) if v.target == c.name));
                    let bindables = codegen::ancestor_bindables(c, module, &table);
                    for error in codegen::computed::rule_errors(
                        &c.name,
                        &c.fields,
                        &c.computed_overrides,
                        Some(bindables.into_iter().collect()),
                        subscribes,
                    ) {
                        errors.item_local(error);
                    }

                    // `vm.field` / `vm.command.execute()` / `vm.command.can_execute` references
                    // inside this component's `view { ... }` tree, checked against whichever
                    // `#[param]` field's type names a component/viewmodel that's actually in scope
                    // (see `find_vm_fields`). Only applies if a matching `Item::View` exists in this
                    // same `modules` slice — nothing to walk otherwise.
                    if let Some(view) =
                        modules
                            .iter()
                            .flat_map(|m| &m.items)
                            .find_map(|item| match item {
                                Item::View(v) if v.target == c.name => Some(v),
                                _ => None,
                            })
                    {
                        let vm_fields = find_vm_fields(
                            module,
                            &c.name,
                            &c.fields,
                            &table,
                            &known_type_names,
                            &mut errors,
                        );
                        for let_binding in &view.lets {
                            check_vm_references(
                                &let_binding.element,
                                module,
                                &c.name,
                                &vm_fields,
                                &table,
                                None,
                                false,
                                &mut errors,
                            );
                            check_dynamic_child_hosts(
                                &let_binding.element,
                                module,
                                &c.name,
                                &table,
                                &mut errors,
                            );
                            check_static_content_shapes(
                                &let_binding.element,
                                module,
                                &c.name,
                                &table,
                                &mut errors,
                            );
                            check_attached_properties(
                                &let_binding.element,
                                module,
                                &c.name,
                                &table,
                                &mut errors,
                            );
                            check_shortcut_attrs(
                                &let_binding.element,
                                module,
                                &c.name,
                                &table,
                                &mut errors,
                            );
                            check_context_menu_attributes(
                                &let_binding.element,
                                &c.name,
                                &mut errors,
                            );
                            check_binding_assignments(
                                &let_binding.element,
                                module,
                                c,
                                &table,
                                None,
                                view.template_header
                                    .as_ref()
                                    .map(|header| header.parent_alias.as_str()),
                                &mut errors,
                            );
                        }
                        // Phase 0 (docs/design/runtime/ui_tree_design.md): `view.root` is now a bare
                        // `ast::ViewBody` — resolve it to the concrete `ElementNode` every other
                        // check below still expects, exactly the way `codegen::generate_view` does
                        // (a composable `base` implicitly wraps the whole body; otherwise the body
                        // must reduce to exactly one literal child).
                        let is_composed = table.resolve(module, &c.name).is_some_and(|info| {
                            info.composed_shape.is_some() || info.host_composition_base.is_some()
                        });
                        match codegen::resolve_view_root_element(
                            &view.root,
                            c.base.as_deref(),
                            is_composed,
                        ) {
                            Some(resolved_root) => {
                                check_vm_references(
                                    &resolved_root,
                                    module,
                                    &c.name,
                                    &vm_fields,
                                    &table,
                                    c.base.as_deref(),
                                    false,
                                    &mut errors,
                                );
                                check_dynamic_child_hosts(
                                    &resolved_root,
                                    module,
                                    &c.name,
                                    &table,
                                    &mut errors,
                                );
                                check_static_content_shapes(
                                    &resolved_root,
                                    module,
                                    &c.name,
                                    &table,
                                    &mut errors,
                                );
                                check_attached_properties(
                                    &resolved_root,
                                    module,
                                    &c.name,
                                    &table,
                                    &mut errors,
                                );
                                check_shortcut_attrs(
                                    &resolved_root,
                                    module,
                                    &c.name,
                                    &table,
                                    &mut errors,
                                );
                                check_context_menu_attributes(&resolved_root, &c.name, &mut errors);
                                check_binding_assignments(
                                    &resolved_root,
                                    module,
                                    c,
                                    &table,
                                    None,
                                    view.template_header
                                        .as_ref()
                                        .map(|header| header.parent_alias.as_str()),
                                    &mut errors,
                                );
                                check_match_exhaustiveness(
                                    &resolved_root,
                                    c,
                                    &vm_fields,
                                    module,
                                    &table,
                                    &enum_variants,
                                    &mut errors,
                                );
                                check_arm_bindings(&resolved_root, c, &mut errors);
                                let parts = view.parts();
                                if let Some(name) = free_names::binding_read_outside_its_arm(parts)
                                    && !c.fields.iter().any(|field| field.name == name)
                                {
                                    errors.item_local(format!(
                                        "{}: {}",
                                        c.name,
                                        free_names::outside_its_arm_message(&name)
                                    ));
                                }
                                if let Some(name) =
                                    free_names::nested_view_reads_binding(view.parts())
                                    && !c.fields.iter().any(|field| field.name == name)
                                {
                                    errors.item_local(format!(
                                        "{}: a nested `view! {{ .. }}` reads `{name}`, which only the row or the \
                                         arm around it has; it is built later and reads the values of the \
                                         component alone",
                                        c.name
                                    ));
                                }
                                check_let_elements_in_rows(&resolved_root, c, &mut errors);
                                for binding in &view.lets {
                                    check_let_elements_in_rows(&binding.element, c, &mut errors);
                                }
                                check_param_owner_references(c, &mut errors);
                            }
                            None => errors.registry_dependent(format!(
                                "{}: view root must be exactly one element unless it inherits a \
                                 composable base",
                                c.name
                            )),
                        }
                    }
                }
                Item::ViewModel(viewmodel) => {
                    // Rule 19 (viewmodel must not reference view/builtin elements) holds by
                    // construction: `ViewModelDef` has no `view` body in this AST.
                    for field in &viewmodel.fields {
                        if field.kind == FieldKind::State {
                            errors.item_local(format!(
                                "{}.{}: #[state] is only allowed on a component",
                                viewmodel.name, field.name
                            ));
                        }
                    }
                    for error in codegen::computed::rule_errors(
                        &viewmodel.name,
                        &viewmodel.fields,
                        &[],
                        None,
                        true,
                    ) {
                        errors.item_local(error);
                    }
                }
                Item::Store(store) => {
                    // Rule 19 holds by construction here too: `StoreDef` has no `view` body in
                    // this AST (same `attr_frontend::fields_from_item_struct` frontend a
                    // `viewmodel` uses, which has no syntax that could carry an `ElementNode`).
                    for field in &store.fields {
                        if field.kind == FieldKind::State {
                            errors.item_local(format!(
                                "{}.{}: #[state] is only allowed on a component",
                                store.name, field.name
                            ));
                        }
                    }
                    for error in
                        codegen::computed::rule_errors(&store.name, &store.fields, &[], None, true)
                    {
                        errors.item_local(error);
                    }
                }
                Item::Enum(_) | Item::View(_) => {}
            }
        }
    }

    errors.diagnostics
}

#[derive(Clone, Copy)]
struct ForBinding<'a> {
    name: &'a str,
    source: NameSource<'a>,
    /// The `for` or the arm this one is in.
    outer: Option<&'a ForBinding<'a>>,
}

/// Where a name of a view body comes from.
#[derive(Clone, Copy)]
enum NameSource<'a> {
    /// `for name in collection`.
    Items(&'a ViewExpr),
    /// `match subject { Some(name) => .. }`.
    Arm {
        subject: &'a ViewExpr,
        pattern: &'a str,
    },
}

impl<'a> ForBinding<'a> {
    fn is_item(&self) -> bool {
        matches!(self.source, NameSource::Items(_))
    }

    /// The nearest `for`, this one first.
    fn row(self) -> Option<ForBinding<'a>> {
        if self.is_item() {
            Some(self)
        } else {
            self.outer?.row()
        }
    }

    /// The nearest `for` or arm, this one first, whose name is `name`.
    fn named(&'a self, name: &str) -> Option<&'a ForBinding<'a>> {
        if self.name == name {
            Some(self)
        } else {
            self.outer?.named(name)
        }
    }
}

fn check_binding_assignments(
    node: &ElementNode,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    scope: Option<ForBinding<'_>>,
    template_parent_alias: Option<&str>,
    errors: &mut ValidationErrors,
) {
    let for_binding = scope.and_then(ForBinding::row);
    let target_info = table.resolve(from, &node.type_path);
    for attribute in &node.attributes {
        if attribute.kind != AssignmentKind::Once
            && let Some(macro_name) = unsupported_dependency_macro(&attribute.value, component)
        {
            errors.item_local(format!(
                "{}: {}:{}: cannot safely analyze dependencies inside `{macro_name}!`; wrap the whole RHS in once!(...) to evaluate it only during initialization",
                component.name, attribute.span.line, attribute.span.column
            ));
        }
        let owner_location = format!("{}:{}", attribute.span.line, attribute.span.column);
        let lexical_roots: Vec<&str> = for_binding
            .map(|binding| binding.name)
            .into_iter()
            .chain(template_parent_alias)
            .collect();
        if attribute.kind != AssignmentKind::Once {
            for path in view_expr_checked_owner_paths(&attribute.value, component, &lexical_roots) {
                check_owner_path(
                    &path,
                    false,
                    from,
                    component,
                    table,
                    &owner_location,
                    errors,
                );
            }
        }
        if attribute.kind == AssignmentKind::TwoWay
            && !(for_binding.is_some()
                && targets_inherited_bindable(&attribute.value, from, component, table))
            && let Some(path) = two_way_owner_path(&attribute.value, component, &lexical_roots)
        {
            match target_info {
                Some(info) if info.two_way_fields.contains(&attribute.name) => {}
                // Issue #362: a property the resolved `TypeInfo` does not declare is inherited
                // from an ancestor this expansion cannot resolve; the declaring ancestor's props
                // macro decides (and reports) its two-way support.
                Some(info)
                    if !info.field_types.contains_key(&attribute.name)
                        && !info
                            .effective_fields
                            .iter()
                            .any(|f| f.name == attribute.name)
                        && !info
                            .param_fields
                            .iter()
                            .any(|(param, _)| param == &attribute.name) => {}
                Some(_) => errors.registry_dependent(format!(
                    "{}: {owner_location}: `{}.{}` does not support #[two_way]",
                    component.name, node.type_path, attribute.name
                )),
                None => {}
            }
            check_owner_path(&path, true, from, component, table, &owner_location, errors);
        } else if attribute.kind == AssignmentKind::TwoWay {
            let location = format!("{}:{}", attribute.span.line, attribute.span.column);
            match target_info {
                Some(info) if info.two_way_fields.contains(&attribute.name) => {}
                // Issue #362: a property the resolved `TypeInfo` does not declare is inherited
                // from an ancestor this expansion cannot resolve; the declaring ancestor's props
                // macro decides (and reports) its two-way support.
                Some(info)
                    if !info.field_types.contains_key(&attribute.name)
                        && !info
                            .effective_fields
                            .iter()
                            .any(|f| f.name == attribute.name)
                        && !info
                            .param_fields
                            .iter()
                            .any(|(param, _)| param == &attribute.name) => {}
                Some(_) => errors.registry_dependent(format!(
                    "{}: {location}: `{}.{}` does not support #[two_way]",
                    component.name, node.type_path, attribute.name
                )),
                None => {}
            }

            if let Some(for_binding) = for_binding {
                check_for_item_two_way_target(
                    &attribute.value,
                    for_binding,
                    from,
                    component,
                    table,
                    &location,
                    template_parent_alias,
                    errors,
                );
            } else {
                match &attribute.value {
                    ViewExpr::Path(path) if path.len() == 1 => {
                        let source = &path[0];
                        match component.fields.iter().find(|field| &field.name == source) {
                            Some(field)
                                if matches!(field.kind, FieldKind::Prop | FieldKind::State) => {}
                            Some(field) => errors.item_local(format!(
                                "{}: {location}: `{source}` is {:?}; a two-way source must be a mutable #[prop] or #[state] field",
                                component.name, field.kind
                            )),
                            None => errors.item_local(format!(
                                "{}: {location}: unknown two-way source `{source}`",
                                component.name
                            )),
                        }
                    }
                    ViewExpr::Path(path) if path.len() == 2 => {
                        let owner = &path[0];
                        let property = &path[1];
                        if template_parent_alias.is_some_and(|alias| owner == alias) {
                            match table.resolve(from, &component.name) {
                                Some(info) if info.fields.contains_key(property) => {}
                                Some(_) => errors.registry_dependent(format!(
                                    "{}: {location}: template parent `{owner}` has no property `{property}`",
                                    component.name
                                )),
                                None => errors.registry_dependent(format!(
                                    "{}: {location}: cannot resolve template parent type `{}`",
                                    component.name, component.name
                                )),
                            }
                        } else {
                            match component.fields.iter().find(|field| &field.name == owner) {
                                Some(field)
                                    if field
                                        .attrs
                                        .iter()
                                        .any(|attr| matches!(attr, Attr::Bindable))
                                        =>
                                {
                                    let owner_ty = strip_rc_wrapper(&field.ty);
                                    match table.resolve(from, owner_ty) {
                                        Some(info) if info.fields.contains_key(property) => {}
                                        Some(_) => errors.registry_dependent(format!(
                                            "{}: {location}: bindable owner `{owner}` has no property `{property}`",
                                            component.name
                                        )),
                                        None => errors.registry_dependent(format!(
                                            "{}: {location}: cannot resolve bindable owner type `{owner_ty}`",
                                            component.name
                                        )),
                                    }
                                }
                                Some(_) => errors.item_local(format!(
                                    "{}: {location}: `{owner}` is not a direct #[bindable] owner",
                                    component.name
                                )),
                                None => errors.item_local(format!(
                                    "{}: {location}: unknown bindable owner `{owner}`",
                                    component.name
                                )),
                            }
                        }
                    }
                    ViewExpr::Path(path) => errors.item_local(format!(
                        "{}: {location}: unsupported two-way path `{}`; use a component field or direct bindable owner.field",
                        component.name,
                        path.join(".")
                    )),
                    _ => errors.item_local(format!(
                        "{}: {location}: two-way RHS must be a writable component field or direct bindable owner.field",
                        component.name
                    )),
                }
            }
        }
        check_binding_assignments_in_expr(
            &attribute.value,
            from,
            component,
            table,
            scope,
            template_parent_alias,
            errors,
        );
    }
    for child in &node.children {
        match child {
            ChildEntry::Literal(element) => check_binding_assignments(
                element,
                from,
                component,
                table,
                scope,
                template_parent_alias,
                errors,
            ),
            ChildEntry::Ref(_) => {}
            ChildEntry::If {
                condition,
                then_branch,
                else_branch,
            } => {
                check_owner_paths_in_subject(
                    condition,
                    from,
                    component,
                    table,
                    for_binding,
                    template_parent_alias,
                    errors,
                );
                for child in then_branch.iter().chain(else_branch) {
                    check_binding_assignment_child(
                        child,
                        from,
                        component,
                        table,
                        scope,
                        template_parent_alias,
                        errors,
                    );
                }
            }
            ChildEntry::Match { value, arms } => {
                check_owner_paths_in_subject(
                    value,
                    from,
                    component,
                    table,
                    for_binding,
                    template_parent_alias,
                    errors,
                );
                for arm in arms {
                    let binding = codegen::arm_pattern_binding(&arm.pattern);
                    let arm_scope = binding.as_deref().map(|name| ForBinding {
                        name,
                        source: NameSource::Arm {
                            subject: value,
                            pattern: &arm.pattern,
                        },
                        outer: scope.as_ref(),
                    });
                    for child in &arm.body {
                        check_binding_assignment_child(
                            child,
                            from,
                            component,
                            table,
                            arm_scope.or(scope),
                            template_parent_alias,
                            errors,
                        );
                    }
                }
            }
            ChildEntry::For {
                binding,
                collection,
                body,
            } => {
                for child in body {
                    check_binding_assignment_child(
                        child,
                        from,
                        component,
                        table,
                        Some(ForBinding {
                            name: binding,
                            source: NameSource::Items(collection),
                            outer: scope.as_ref(),
                        }),
                        template_parent_alias,
                        errors,
                    );
                }
            }
        }
    }
}

fn check_for_item_two_way_target(
    expr: &ViewExpr,
    for_binding: ForBinding<'_>,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    location: &str,
    template_parent_alias: Option<&str>,
    errors: &mut ValidationErrors,
) {
    let ViewExpr::Path(path) = expr else {
        errors.item_local(format!(
            "{}: {location}: two-way binding in a `for` item template must target a direct `{}` field path",
            component.name, for_binding.name
        ));
        return;
    };
    let [owner, property] = path.as_slice() else {
        errors.item_local(format!(
            "{}: {location}: unsupported two-way `for` item path `{}`; use `{}.field`",
            component.name,
            path.join("."),
            for_binding.name
        ));
        return;
    };
    let Some(for_binding) = for_binding.named(owner).filter(|named| named.is_item()) else {
        errors.item_local(format!(
            "{}: {location}: two-way binding in a `for` item template must target `{}.field`",
            component.name, for_binding.name
        ));
        return;
    };

    let item_info =
        match resolve_for_item_info(for_binding, from, component, table, template_parent_alias) {
            Ok(info) => info,
            Err((dependency, reason)) => {
                let message = format!(
                    "{}: {location}: cannot use `{}` as a two-way `for` item target: {reason}",
                    component.name,
                    path.join(".")
                );
                match dependency {
                    ValidationDependency::ItemLocal => errors.item_local(message),
                    ValidationDependency::RegistryDependent => errors.registry_dependent(message),
                }
                return;
            }
        };
    match item_info.fields.get(property) {
        Some(FieldKind::Prop | FieldKind::Observable) => {}
        Some(kind) => errors.registry_dependent(format!(
            "{}: {location}: `{}.{property}` is {kind:?}; a two-way `for` item target must be a mutable #[prop] or #[observable] field",
            component.name, for_binding.name
        )),
        None => errors.registry_dependent(format!(
            "{}: {location}: `for` item type has no property `{property}`",
            component.name
        )),
    }
}

/// PR #169 review remediation, round 2 (A1): returns a classified `(ValidationDependency, String)`
/// error rather than a bare `String` — this helper's own branches genuinely mix item-local
/// reasons (an unknown/non-`#[bindable]` own field) with registry-dependent ones (a `table.resolve`
/// miss), so the caller (`check_for_item_two_way_target`) must not blanket-classify whatever comes
/// back; each branch tags its own reason at the point it's produced.
fn resolve_for_item_info<'a>(
    for_binding: &ForBinding<'_>,
    from: &Module,
    component: &ComponentDef,
    table: &'a SymbolTable,
    template_parent_alias: Option<&str>,
) -> Result<&'a crate::codegen::TypeInfo, (ValidationDependency, String)> {
    let item_type =
        resolve_for_item_type(for_binding, from, component, table, template_parent_alias)?;
    resolve_type_ref_info(&item_type, table).ok_or_else(|| {
        (
            ValidationDependency::RegistryDependent,
            format!(
                "cannot resolve `for` item type `{}`",
                item_type.declared_type()
            ),
        )
    })
}

/// The type of what `scope` names: an item of a `for`, or what an arm takes out.
fn resolve_scope_type(
    scope: &ForBinding<'_>,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    template_parent_alias: Option<&str>,
) -> Result<ResolvedTypeRef, (ValidationDependency, String)> {
    let NameSource::Arm { subject, pattern } = scope.source else {
        return resolve_for_item_type(scope, from, component, table, template_parent_alias);
    };
    let subject = resolve_path(
        subject,
        scope.outer,
        from,
        component,
        table,
        template_parent_alias,
        |subject, context| resolve_view_expr_type(subject, context),
    )?;
    subject.some_payload(pattern, from, table).ok_or_else(|| {
        (
            ValidationDependency::ItemLocal,
            format!("the type of `{}` is not known here", scope.name),
        )
    })
}

fn resolve_for_item_type(
    for_binding: &ForBinding<'_>,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    template_parent_alias: Option<&str>,
) -> Result<ResolvedTypeRef, (ValidationDependency, String)> {
    let NameSource::Items(collection) = for_binding.source else {
        return Err((
            ValidationDependency::ItemLocal,
            format!("`{}` is not a `for` item", for_binding.name),
        ));
    };
    let resolved = resolve_path(
        collection,
        for_binding.outer,
        from,
        component,
        table,
        template_parent_alias,
        |collection, context| resolve_collection(collection, context),
    )?;
    let unstable = || {
        (
            ValidationDependency::ItemLocal,
            format!(
                "collection type `{}` does not provide stable Vec<Rc<T>> item identity",
                resolved.expression.declared_type
            ),
        )
    };
    if resolved.collection_identity() != CollectionIdentity::RcIdentity {
        return Err(unstable());
    }
    resolved
        .collection_item_type()
        .cloned()
        .ok_or_else(unstable)
}

/// Runs `resolve` on the path `expr`, which may start with a name of `scope`, a field or the
/// template's parent.
fn resolve_path<T>(
    expr: &ViewExpr,
    scope: Option<&ForBinding<'_>>,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    template_parent_alias: Option<&str>,
    resolve: impl FnOnce(
        &ViewExpr,
        &ResolutionContext<'_>,
    ) -> Result<T, crate::type_resolution::ResolutionFailure>,
) -> Result<T, (ValidationDependency, String)> {
    let item_local = |reason: String| (ValidationDependency::ItemLocal, reason);
    let ViewExpr::Path(path) = expr else {
        return Err(item_local(
            "collection is not a statically resolvable path".to_string(),
        ));
    };
    let named = scope.and_then(|scope| scope.named(&path[0]));
    let named_type = named
        .map(|named| resolve_scope_type(named, from, component, table, template_parent_alias))
        .transpose()?;
    if named.is_none() && template_parent_alias != Some(path[0].as_str()) {
        let root = &path[0];
        let field = component.fields.iter().find(|field| &field.name == root);
        let Some(field) = field else {
            return Err(item_local(if path.len() == 1 {
                format!("collection `{root}` is not a component field")
            } else {
                format!("collection owner `{root}` is not a component field")
            }));
        };
        let is_owner = field
            .attrs
            .iter()
            .any(|attr| matches!(attr, Attr::Bindable));
        if path.len() > 1 && !is_owner {
            return Err(item_local(format!(
                "collection owner `{root}` is not #[bindable]"
            )));
        }
    }
    let own_fields: HashMap<String, String> = component
        .fields
        .iter()
        .filter(|field| named.is_none_or(|named| named.name != field.name))
        .map(|field| (field.name.clone(), field.ty.clone()))
        .collect();
    let template_parent_type = template_parent_alias
        .map(|_| ResolvedTypeRef::from_module(component.name.clone(), from, table));
    let context = ResolutionContext {
        from,
        table,
        own_fields: &own_fields,
        lexical_name: named.map(|named| named.name),
        lexical_type: named_type.as_ref(),
        template_parent_alias,
        template_parent_type: template_parent_type.as_ref(),
    };
    resolve(expr, &context).map_err(|failure| {
        use crate::type_resolution::ResolutionFailure as Failure;
        match failure {
            Failure::UnknownOwnerType(owner) => (
                ValidationDependency::RegistryDependent,
                format!("cannot resolve collection owner type `{owner}`"),
            ),
            Failure::UnknownField { owner, field } => (
                ValidationDependency::RegistryDependent,
                format!("bindable owner `{owner}` has no collection `{field}`"),
            ),
            Failure::UnknownOwner(owner) => item_local(format!(
                "collection owner `{owner}` is not a component field"
            )),
            Failure::UnknownOwnField(field) => {
                item_local(format!("collection `{field}` is not a component field"))
            }
            Failure::UnsupportedPath(path) => item_local(format!(
                "collection path `{path}` is not a direct component or bindable-owner field"
            )),
            Failure::NotStaticPath => {
                item_local("collection is not a statically resolvable path".to_string())
            }
        }
    })
}

/// Issue #138: the owner fields of `component` — `#[bindable]` and `#[environment]` fields — with
/// the Observable type each one holds.
fn owner_root_type<'a>(component: &'a ComponentDef, name: &str) -> Option<&'a str> {
    component
        .fields
        .iter()
        .find(|field| field.name == name)
        .filter(|field| {
            field.kind == FieldKind::Environment
                || field
                    .attrs
                    .iter()
                    .any(|attr| matches!(attr, Attr::Bindable))
        })
        .map(|field| codegen::strip_rc_wrapper(&field.ty))
}

/// Every owner path `expr` reads that this pass checks: markers (`crate::owner_path`) and dotted
/// paths of three or more segments or rooted at an `#[environment]` field. Paths rooted at a
/// lexical name (`for` item, template parent alias) keep their own pre-existing checks.
fn view_expr_checked_owner_paths(
    expr: &ViewExpr,
    component: &ComponentDef,
    lexical_roots: &[&str],
) -> Vec<crate::owner_path::OwnerPath> {
    use crate::owner_path::OwnerPath;
    let lexical = |path: &OwnerPath| {
        path.root_name()
            .is_some_and(|root| lexical_roots.contains(&root))
    };
    match expr {
        ViewExpr::Path(path) => OwnerPath::from_dotted(path)
            .filter(|owner_path| !lexical(owner_path))
            .filter(|_owner_path| {
                path.len() >= 3
                    || component
                        .fields
                        .iter()
                        .any(|field| field.name == path[0] && field.kind == FieldKind::Environment)
            })
            .into_iter()
            .collect(),
        ViewExpr::Expr(expr) => crate::owner_path::owner_paths_in_expr(expr)
            .into_iter()
            .filter(|owner_path| !lexical(owner_path))
            .filter(|owner_path| match owner_path.root_name() {
                Some(root) => owner_root_type(component, root).is_some(),
                None => true,
            })
            .collect(),
        ViewExpr::TFluent(_, args) => args
            .iter()
            .flat_map(|(_, value)| view_expr_checked_owner_paths(value, component, lexical_roots))
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a TwoWay target is a property of a `#[bindable]` that an ancestor declares. An arm
/// binding of that name comes first (`free_names::binding_read_outside_its_arm`).
fn targets_inherited_bindable(
    expr: &ViewExpr,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
) -> bool {
    let ViewExpr::Path(path) = expr else {
        return false;
    };
    let is_bound = from.items.iter().any(|item| {
        matches!(item, Item::View(view) if view.target == component.name
            && free_names::arm_bindings(view.parts()).contains(&path[0]))
    });
    path.len() == 2
        && !is_bound
        && codegen::ancestor_bindables(component, from, table).contains(&path[0])
}

/// A TwoWay target that is a single owner path handled by `check_owner_path`.
fn two_way_owner_path(
    expr: &ViewExpr,
    component: &ComponentDef,
    lexical_roots: &[&str],
) -> Option<crate::owner_path::OwnerPath> {
    match expr {
        ViewExpr::Path(path)
            if path.len() == 2
                && !lexical_roots.contains(&path[0].as_str())
                && !component.fields.iter().any(|field| field.name == path[0]) =>
        {
            crate::owner_path::OwnerPath::from_dotted(path)
        }
        ViewExpr::Path(_) => view_expr_checked_owner_paths(expr, component, lexical_roots)
            .into_iter()
            .next(),
        ViewExpr::Expr(syn::Expr::Macro(marker)) => {
            crate::owner_path::OwnerPath::from_marker(marker)
        }
        _ => None,
    }
}

fn check_owner_paths_in_subject(
    expr: &ViewExpr,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    for_binding: Option<ForBinding<'_>>,
    template_parent_alias: Option<&str>,
    errors: &mut ValidationErrors,
) {
    let lexical_roots: Vec<&str> = for_binding
        .map(|binding| binding.name)
        .into_iter()
        .chain(template_parent_alias)
        .collect();
    for path in view_expr_checked_owner_paths(expr, component, &lexical_roots) {
        check_owner_path(
            &path,
            false,
            from,
            component,
            table,
            "control-flow subject",
            errors,
        );
    }
}

/// `Rc<U>` → `U`, `Option<Rc<U>>` → `U` (with `optional`), anything else → `None`.
fn owner_segment_inner_type(ty: &str, optional: bool) -> Result<&str, &'static str> {
    let ty = ty.trim();
    let option_inner = ["std::option::Option<", "option::Option<", "Option<"]
        .iter()
        .find_map(|prefix| {
            ty.strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix('>'))
        });
    match (option_inner, optional) {
        (Some(inner), true) => {
            let unwrapped = codegen::strip_rc_wrapper(inner);
            if unwrapped == inner.trim() {
                Err("must be `Option<Rc<..>>` to be optional-chained")
            } else {
                Ok(unwrapped)
            }
        }
        (Some(_), false) => Err("is optional — chain through it with `?`"),
        (None, true) => Err("is not an `Option` — remove the `?`"),
        (None, false) => {
            let unwrapped = codegen::strip_rc_wrapper(ty);
            if unwrapped == ty {
                Err("must be `Rc<..>` to read a property through it")
            } else {
                Ok(unwrapped)
            }
        }
    }
}

/// `docs/specs/dsl_spec.md` §13 rule 12 for one owner path. Checks every step whose owner type is
/// declared in this compilation unit (`table`); the first step whose type it cannot see (external
/// crate, alias) ends the check — rustc then checks the generated getters/setters/trait bounds.
fn check_owner_path(
    path: &crate::owner_path::OwnerPath,
    two_way: bool,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    location: &str,
    errors: &mut ValidationErrors,
) {
    use crate::owner_path::OwnerRoot;
    let display = path.display();
    if two_way && path.is_optional() {
        errors.item_local(format!(
            "{}: {location}: two-way target `{display}` reads through an optional (`?`) owner; unwrap it first with `if let Some(..) = ..` or pass it to a child component's #[bindable]",
            component.name
        ));
        return;
    }
    let mut owner_ty: String = match &path.root {
        OwnerRoot::Name(root) => match owner_root_type(component, root) {
            Some(ty) => ty.to_string(),
            // A name that is no field of this component is lexical (an `if let`/`match` binding):
            // its payload type is checked by rustc through the generated getters/setters.
            None if !component.fields.iter().any(|field| &field.name == root) => return,
            None => {
                errors.item_local(format!(
                    "{}: {location}: `{display}`: `{root}` is not an owner (a #[bindable] or #[environment] field, a store `Type::instance()`, or a binding)",
                    component.name
                ));
                return;
            }
        },
        OwnerRoot::Store(type_path) => {
            let name = type_path.rsplit("::").next().unwrap_or(type_path);
            match table
                .resolve(from, type_path)
                .or_else(|| table.resolve(from, name))
            {
                Some(info) if info.is_store => name.to_string(),
                Some(_) => {
                    errors.registry_dependent(format!(
                        "{}: {location}: `{display}`: `{type_path}` is not a #[elwindui::store] type",
                        component.name
                    ));
                    return;
                }
                None => return,
            }
        }
    };
    let last = path.segments.len() - 1;
    for (index, segment) in path.segments.iter().enumerate() {
        let Some(info) = table.resolve(from, &owner_ty) else {
            return;
        };
        let Some(kind) = info.fields.get(&segment.name) else {
            errors.registry_dependent(format!(
                "{}: {location}: `{display}`: `{owner_ty}` has no property `{}`",
                component.name, segment.name
            ));
            return;
        };
        if index == last {
            if two_way
                && !matches!(
                    kind,
                    FieldKind::Observable | FieldKind::Prop | FieldKind::State
                )
            {
                errors.registry_dependent(format!(
                    "{}: {location}: two-way target `{display}`: `{owner_ty}.{}` is read-only ({kind:?})",
                    component.name, segment.name
                ));
            }
            return;
        }
        let Some(ty) = info.value_field_types.get(&segment.name) else {
            return;
        };
        match owner_segment_inner_type(ty, segment.optional) {
            Ok(inner) => owner_ty = inner.to_string(),
            Err(reason) => {
                errors.registry_dependent(format!(
                    "{}: {location}: `{display}`: `{owner_ty}.{}` ({ty}) {reason}",
                    component.name, segment.name
                ));
                return;
            }
        }
    }
}

fn unsupported_dependency_macro(expr: &ViewExpr, component: &ComponentDef) -> Option<String> {
    match expr {
        ViewExpr::TFluent(_, args) => args
            .iter()
            .find_map(|(_, value)| unsupported_dependency_macro(value, component)),
        ViewExpr::Expr(expr) => {
            struct Collector<'a> {
                unsupported: Option<String>,
                component: &'a ComponentDef,
            }
            impl<'ast> Visit<'ast> for Collector<'_> {
                fn visit_expr_macro(&mut self, node: &'ast syn::ExprMacro) {
                    let name = node
                        .mac
                        .path
                        .segments
                        .last()
                        .map(|segment| segment.ident.to_string())
                        .unwrap_or_default();
                    // `cfg!` never changes.
                    if crate::owner_path::is_owner_path_marker(node) || name == "cfg" {
                        return;
                    }
                    // Issue #138: an opaque macro is analyzable when its arguments name at least
                    // one owner path (a store, or a #[bindable]/#[environment] field).
                    let names_an_owner = crate::owner_path::owner_paths_in_tokens(&node.mac.tokens)
                        .iter()
                        .any(|path| match &path.root {
                            crate::owner_path::OwnerRoot::Store(_) => true,
                            crate::owner_path::OwnerRoot::Name(root) => {
                                owner_root_type(self.component, root).is_some()
                            }
                        });
                    if names_an_owner {
                        return;
                    }
                    if let Some(arguments) = crate::std_macros::arguments(&node.mac) {
                        for argument in &arguments {
                            self.visit_expr(argument);
                        }
                        return;
                    }
                    self.unsupported.get_or_insert(name);
                }
            }
            let mut collector = Collector {
                unsupported: None,
                component,
            };
            collector.visit_expr(expr);
            collector.unsupported
        }
        ViewExpr::Element(element) => element
            .attributes
            .iter()
            .find_map(|attribute| unsupported_dependency_macro(&attribute.value, component)),
        ViewExpr::Closure {
            body: ClosureBody::Element(element),
            ..
        } => element
            .attributes
            .iter()
            .find_map(|attribute| unsupported_dependency_macro(&attribute.value, component)),
        // A deferred view's value is never reactively resynced (Issue #162 §3.9), so whatever
        // macros its own nested body uses are irrelevant to *this* dependency-macro check, which
        // exists only to police attribute values that participate in reactive resync.
        ViewExpr::Path(_) | ViewExpr::Closure { .. } | ViewExpr::DeferredView(_) => None,
    }
}

fn check_binding_assignment_child(
    child: &ChildEntry,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    for_binding: Option<ForBinding<'_>>,
    template_parent_alias: Option<&str>,
    errors: &mut ValidationErrors,
) {
    if let ChildEntry::Literal(element) = child {
        check_binding_assignments(
            element,
            from,
            component,
            table,
            for_binding,
            template_parent_alias,
            errors,
        );
    } else {
        let wrapper = ElementNode {
            type_path: String::new(),
            modifiers: Vec::new(),
            attributes: Vec::new(),
            attached: Vec::new(),
            attribute_shortcuts: Vec::new(),
            children: vec![child.clone()],
        };
        check_binding_assignments(
            &wrapper,
            from,
            component,
            table,
            for_binding,
            template_parent_alias,
            errors,
        );
    }
}

fn check_binding_assignments_in_expr(
    expr: &ViewExpr,
    from: &Module,
    component: &ComponentDef,
    table: &SymbolTable,
    for_binding: Option<ForBinding<'_>>,
    template_parent_alias: Option<&str>,
    errors: &mut ValidationErrors,
) {
    match expr {
        ViewExpr::Element(element) => check_binding_assignments(
            element,
            from,
            component,
            table,
            for_binding,
            template_parent_alias,
            errors,
        ),
        ViewExpr::Closure {
            body: ClosureBody::Element(element),
            ..
        } => check_binding_assignments(
            element,
            from,
            component,
            table,
            for_binding,
            template_parent_alias,
            errors,
        ),
        _ => {}
    }
}

/// `docs/specs/dsl_spec.md` §13 rule 13: a `#[param]` initializer is evaluated once at
/// construction and must stay static, so it may not read a store/viewmodel through an owner path —
/// a `#[bindable]`/`#[environment]`-rooted chain, `Type::instance()`, or an optional chain.
fn check_param_owner_references(component: &ComponentDef, errors: &mut ValidationErrors) {
    use crate::owner_path::OwnerRoot;
    for field in &component.fields {
        if field.kind != FieldKind::Param {
            continue;
        }
        let Some(crate::ast::Initializer::Expr(initializer)) = &field.initializer else {
            continue;
        };
        let mut lowered = initializer.clone();
        crate::owner_path::lower_owner_paths(&mut lowered);
        for path in crate::owner_path::owner_paths_in_expr(&lowered) {
            let reads_owner = match &path.root {
                OwnerRoot::Store(_) => true,
                OwnerRoot::Name(root) => owner_root_type(component, root).is_some(),
            };
            if reads_owner {
                errors.item_local(format!(
                    "{}: #[param] `{}` reads `{}`; a #[param] is fixed at construction and may not reference a store/viewmodel — bind it from the view or use a #[prop]/#[computed] (§13 rule 13)",
                    component.name,
                    field.name,
                    path.display()
                ));
            }
        }
    }
}

/// Whether an arm pattern introduces a binding (`Some(doc)`), as opposed to matching only paths,
/// literals and wildcards (`Some(_)`, `State::Ready`, `_`), which predate bindings and are left to
/// rustc.
fn pattern_binds_a_name(pattern: &str) -> bool {
    struct Finder(bool);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_pat_ident(&mut self, _: &'ast syn::PatIdent) {
            self.0 = true;
        }
    }
    let Ok(pattern) = syn::parse::Parser::parse_str(syn::Pat::parse_single, pattern) else {
        return false;
    };
    // A bare `Name` pattern parses as an identifier binding but is a unit variant in a DSL match.
    if matches!(pattern, syn::Pat::Ident(_)) {
        return false;
    }
    let mut finder = Finder(false);
    finder.visit_pat(&pattern);
    finder.0
}

/// Issue #138 (`docs/specs/dsl_spec.md` §5): a `match` arm (and a desugared `if let`) may bind
/// exactly one field of a tuple variant to a plain name; the name must not shadow a component
/// field and must be unique within the view (bindings are addressed by name).
fn check_arm_bindings(node: &ElementNode, component: &ComponentDef, errors: &mut ValidationErrors) {
    fn visit_child(
        child: &ChildEntry,
        component: &ComponentDef,
        seen: &mut HashSet<String>,
        errors: &mut ValidationErrors,
    ) {
        match child {
            ChildEntry::Literal(node) => visit_node(node, component, seen, errors),
            ChildEntry::If {
                then_branch,
                else_branch,
                ..
            } => {
                for entry in then_branch.iter().chain(else_branch) {
                    visit_child(entry, component, seen, errors);
                }
            }
            ChildEntry::Match { arms, .. } => {
                for arm in arms {
                    let pattern = arm.pattern.trim();
                    if pattern_binds_a_name(pattern) {
                        match codegen::arm_pattern_binding(pattern) {
                            Some(name) => {
                                if component.fields.iter().any(|field| field.name == name) {
                                    errors.item_local(format!(
                                        "{}: binding `{name}` in `{pattern}` shadows the field `{name}`; choose another name",
                                        component.name
                                    ));
                                } else if !seen.insert(name.clone()) {
                                    errors.item_local(format!(
                                        "{}: binding `{name}` is bound more than once in this view; give each `if let`/`match` binding a distinct name",
                                        component.name
                                    ));
                                }
                            }
                            None => errors.item_local(format!(
                                "{}: unsupported match pattern `{pattern}` — an arm may bind exactly one field of a tuple variant to a name (`Some(doc)`, `State::Loaded(doc)`); multi-field, struct, guarded, nested and `|` patterns are not supported",
                                component.name
                            )),
                        }
                    }
                    for entry in &arm.body {
                        visit_child(entry, component, seen, errors);
                    }
                }
            }
            ChildEntry::For { body, .. } => {
                for entry in body {
                    visit_child(entry, component, seen, errors);
                }
            }
            ChildEntry::Ref(_) => {}
        }
    }
    fn visit_node(
        node: &ElementNode,
        component: &ComponentDef,
        seen: &mut HashSet<String>,
        errors: &mut ValidationErrors,
    ) {
        for child in &node.children {
            visit_child(child, component, seen, errors);
        }
    }
    let mut seen = HashSet::new();
    visit_node(node, component, &mut seen, errors);
}

/// `docs/specs/dsl_spec.md` §5: an element declared with `let` exists once, so a `for` cannot
/// repeat it — neither in its body nor in a branch or an element inside it.
fn check_let_elements_in_rows(
    node: &ElementNode,
    component: &ComponentDef,
    errors: &mut ValidationErrors,
) {
    fn visit_element(node: &ElementNode, in_row: bool, found: &mut Vec<String>) {
        for child in &node.children {
            visit(child, in_row, found);
        }
        let values = node
            .attributes
            .iter()
            .map(|attribute| &attribute.value)
            .chain(node.attached.iter().map(|(_, _, value)| value));
        for value in values {
            if let ViewExpr::Element(element) = value {
                visit_element(element, in_row, found);
            }
        }
    }
    fn visit(entry: &ChildEntry, in_row: bool, found: &mut Vec<String>) {
        match entry {
            ChildEntry::Literal(node) => visit_element(node, in_row, found),
            ChildEntry::Ref(name) if in_row => found.push(name.clone()),
            ChildEntry::Ref(_) => {}
            ChildEntry::If {
                then_branch,
                else_branch,
                ..
            } => {
                for child in then_branch.iter().chain(else_branch) {
                    visit(child, in_row, found);
                }
            }
            ChildEntry::Match { arms, .. } => {
                for child in arms.iter().flat_map(|arm| &arm.body) {
                    visit(child, in_row, found);
                }
            }
            ChildEntry::For { body, .. } => {
                for child in body {
                    visit(child, true, found);
                }
            }
        }
    }
    let mut found = Vec::new();
    visit_element(node, false, &mut found);
    for name in found {
        errors.item_local(format!(
            "{}: `{name}` is declared with `let`, so it exists once and a `for` cannot repeat it (docs/specs/dsl_spec.md §5); write the element itself in the row",
            component.name
        ));
    }
}

fn check_match_exhaustiveness(
    node: &ElementNode,
    component: &ComponentDef,
    vm_fields: &HashMap<&str, &str>,
    module: &Module,
    table: &SymbolTable,
    enum_variants: &HashMap<String, HashSet<String>>,
    errors: &mut ValidationErrors,
) {
    for child in &node.children {
        check_match_in_child(
            child,
            component,
            vm_fields,
            module,
            table,
            enum_variants,
            errors,
        );
    }
}

fn check_match_in_child(
    child: &ChildEntry,
    component: &ComponentDef,
    vm_fields: &HashMap<&str, &str>,
    module: &Module,
    table: &SymbolTable,
    enum_variants: &HashMap<String, HashSet<String>>,
    errors: &mut ValidationErrors,
) {
    match child {
        ChildEntry::Literal(node) => check_match_exhaustiveness(
            node,
            component,
            vm_fields,
            module,
            table,
            enum_variants,
            errors,
        ),
        ChildEntry::Ref(_) => {}
        ChildEntry::If {
            then_branch,
            else_branch,
            ..
        } => {
            for child in then_branch.iter().chain(else_branch) {
                check_match_in_child(
                    child,
                    component,
                    vm_fields,
                    module,
                    table,
                    enum_variants,
                    errors,
                );
            }
        }
        ChildEntry::For { body, .. } => {
            for child in body {
                check_match_in_child(
                    child,
                    component,
                    vm_fields,
                    module,
                    table,
                    enum_variants,
                    errors,
                );
            }
        }
        ChildEntry::Match { value, arms } => {
            let enum_name = match value {
                ViewExpr::Path(path) if path.len() == 1 => component
                    .fields
                    .iter()
                    .find(|field| field.name == path[0])
                    .map(|field| strip_rc_wrapper(&field.ty).to_string()),
                ViewExpr::Path(path) if path.len() == 2 => vm_fields
                    .get(path[0].as_str())
                    .and_then(|vm_ty| table.resolve(module, vm_ty))
                    .and_then(|info| info.field_types.get(&path[1]))
                    .map(|ty| strip_rc_wrapper(ty).to_string()),
                _ => None,
            };
            if let Some(enum_name) = enum_name.and_then(|name| {
                enum_variants
                    .get(name.rsplit("::").next().unwrap_or(&name))
                    .cloned()
            }) {
                let wildcard = arms.iter().any(|arm| arm.pattern.trim() == "_");
                // `arm.pattern`'s source text comes either straight from DSL text (no
                // extra whitespace around `::`) or, for a `view!`-macro-sourced `component`
                // (`component_frontend.rs`), from `proc_macro2::TokenStream::to_string()`, which
                // always re-serializes a qualified path with spaces around `::` (`"Orientation ::
                // Vertical"`) — `.map(str::trim)` on the split segment (not just the whole pattern
                // up front) keeps this variant-name extraction correct in both cases.
                let covered: HashSet<String> = arms
                    .iter()
                    .filter_map(|arm| {
                        // `Loaded(doc)` covers the `Loaded` variant (Issue #138 arm bindings).
                        let pattern = arm.pattern.split('(').next().unwrap_or(&arm.pattern);
                        pattern.rsplit("::").next().map(str::trim)
                    })
                    .filter(|variant| *variant != "_")
                    .map(str::to_string)
                    .collect();
                if !wildcard {
                    let mut missing: Vec<_> = enum_name.difference(&covered).cloned().collect();
                    missing.sort();
                    if !missing.is_empty() {
                        errors.registry_dependent(format!(
                            "{}: match is not exhaustive; missing {}",
                            component.name,
                            missing.join(", ")
                        ));
                    }
                }
            }
            for arm in arms {
                for child in &arm.body {
                    check_match_in_child(
                        child,
                        component,
                        vm_fields,
                        module,
                        table,
                        enum_variants,
                        errors,
                    );
                }
            }
        }
    }
}

/// A component's `#[param]` fields whose type names a `component`/`viewmodel` that's actually in
/// scope from `from` (there's no `#[param]`/injection marker left on `FieldDef` by the time it
/// reaches here, so "names a known type" is the signal used instead; a plain `String`/`i32`/etc.
/// field never matches since those never appear in `known_type_names`). A field whose type *looks*
/// like a component/viewmodel reference (i.e. is defined somewhere in the compilation unit) but
/// isn't resolvable from `from` — not defined locally and not brought in by any `use` — is reported
/// as an unresolved reference rather than silently skipped, matching Rust's own "cannot find type
/// in this scope" (missing `use`) behavior; §12.
fn find_vm_fields<'a>(
    from: &Module,
    owner_name: &str,
    fields: &'a [FieldDef],
    table: &SymbolTable,
    known_type_names: &HashSet<&str>,
    errors: &mut ValidationErrors,
) -> HashMap<&'a str, &'a str> {
    let mut vm_fields = HashMap::new();
    for f in fields {
        let ty = if f.name == "__view_owner" {
            strip_weak_wrapper(&f.ty)
        } else {
            strip_rc_wrapper(&f.ty)
        };
        if !known_type_names.contains(ty) {
            continue;
        }
        if table.resolve(from, ty).is_some() {
            vm_fields.insert(f.name.as_str(), ty);
        } else {
            errors.registry_dependent(format!(
                "{owner_name}.{}: type `{}` is not in scope here — add a `use` for it (or define it in this file)",
                f.name, f.ty
            ));
        }
    }
    vm_fields
}

/// Walks a `view { ... }` element tree checking every attribute expression's `vm.xxx` references
/// (see `check_vm_expr`) against `table`, resolved from `from`'s scope, recursing into children.
/// Also rejects `node` itself naming an `#[abstract]` component (docs/specs/dsl_spec.md 付録A) —
/// except when `node` is *this* call's own `exempt_root_type` (only ever set by the top-level
/// `view.root` call in `validate`'s main loop, to exactly the enclosing component's own `base`):
/// shape/host composition (`Rectangle inherits Shape`, `NotepadWindow inherits Window`) legitimately
/// constructs an otherwise-abstract base as its own view's literal root — `validate_inherits`
/// already enforces that the root must match `base` exactly, so this exemption only ever fires for
/// that one, already-validated case. Recursive children are never exempted (`None` is passed down),
/// so `Shape { .. }` written anywhere *else* in a view (a nested child, a let-binding, an attribute
/// value) is still rejected.
fn check_vm_references(
    node: &ElementNode,
    from: &Module,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    table: &SymbolTable,
    exempt_root_type: Option<&str>,
    dynamic_modifier_context: bool,
    errors: &mut ValidationErrors,
) {
    if exempt_root_type != Some(node.type_path.as_str()) {
        check_not_abstract(node, from, component_name, table, errors);
    }
    check_view_modifiers(
        node,
        from,
        component_name,
        vm_fields,
        table,
        dynamic_modifier_context,
        errors,
    );
    for attribute in &node.attributes {
        if matches!(attribute.value, ViewExpr::DeferredView(_)) {
            check_deferred_view_assignment(node, attribute, from, component_name, table, errors);
        }
        check_vm_expr(
            &attribute.value,
            from,
            component_name,
            vm_fields,
            table,
            errors,
        );
    }
    for (_, _, value) in &node.attached {
        check_vm_expr(value, from, component_name, vm_fields, table, errors);
    }
    for child in &node.children {
        check_child_vm_references(child, from, component_name, vm_fields, table, false, errors);
    }
}

fn check_view_modifiers(
    node: &ElementNode,
    from: &Module,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    table: &SymbolTable,
    dynamic_modifier_context: bool,
    errors: &mut ValidationErrors,
) {
    for modifier in &node.modifiers {
        match modifier {
            ViewModifier::Animation {
                animation, value, ..
            } => {
                if value.len() != 1 {
                    errors.item_local(format!(
                        "{component_name}: `#[animation]` requires exactly one bare trigger field"
                    ));
                }
                check_modifier_expr(animation, from, component_name, vm_fields, table, errors);
            }
            ViewModifier::Transition { transition, .. } => {
                if !dynamic_modifier_context {
                    errors.item_local(format!(
                        "{component_name}: `#[transition]` is only supported on a literal child inside if/match/for"
                    ));
                }
                let bare_type = node
                    .type_path
                    .rsplit("::")
                    .next()
                    .unwrap_or(node.type_path.as_str());
                if matches!(
                    bare_type,
                    "Window"
                        | "TrayIcon"
                        | "ApplicationMenu"
                        | "Menu"
                        | "MenuBar"
                        | "MenuItem"
                        | "MenuBarItem"
                ) {
                    errors.item_local(format!(
                        "{component_name}: `#[transition]` is not supported on `{}`",
                        node.type_path
                    ));
                }
                if let Some(info) = table.resolve(from, &node.type_path)
                    && info.host_composition_base.is_some()
                {
                    errors.registry_dependent(format!(
                        "{component_name}: `#[transition]` requires a UIElement child, but `{}` is a host-composition type",
                        node.type_path
                    ));
                }
                if let Some(info) = table.resolve(from, &node.type_path)
                    && !info.is_native
                    && !info.is_virtual_builtin
                    && info.composed_shape.is_none()
                    && info.host_composition_base.is_none()
                {
                    errors.registry_dependent(format!(
                        "{component_name}: `#[transition]` requires a UIElement child, but `{}` is not a UIElement",
                        node.type_path
                    ));
                }
                check_modifier_expr(transition, from, component_name, vm_fields, table, errors);
            }
        }
    }
}

/// Modifier expressions are ordinary Rust constructor/method expressions. Bare paths still use
/// the normal dependency check, while nested DSL elements, deferred views, and closures are not
/// valid modifier values.
fn check_modifier_expr(
    expr: &ViewExpr,
    from: &Module,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    match expr {
        ViewExpr::Path(_) => check_vm_expr(expr, from, component_name, vm_fields, table, errors),
        ViewExpr::TFluent(_, args) => {
            for (_, arg) in args {
                check_modifier_expr(arg, from, component_name, vm_fields, table, errors);
            }
        }
        ViewExpr::Closure { .. } | ViewExpr::Element(_) | ViewExpr::DeferredView(_) => {
            errors.item_local(format!(
                "{component_name}: animation/transition modifier values must be Rust expressions or paths"
            ));
        }
        ViewExpr::Expr(_) => {}
    }
}

/// Issue #162 §3.13: a `ViewExpr::DeferredView` value (`context_popup: view! { .. }`) may only be
/// assigned to a property declared `ViewFactory`/`Option<ViewFactory>` (any qualified-path
/// spelling that resolves to the same bare type name), via a plain `property: value` or
/// `once!(value)` assignment — never `<=>` (`AssignmentKind::TwoWay`), since a deferred view has no
/// writable target to read back from. `once!(view! { .. })` is a distinct rejection from the target-
/// type check: it's independently meaningless (a deferred view is already only ever built once per
/// popup-open, never resynced — see `codegen.rs`'s dependency-boundary treatment of
/// `ViewExpr::DeferredView`), so it's rejected outright rather than merely made a no-op.
fn check_deferred_view_assignment(
    node: &ElementNode,
    attribute: &ViewAttribute,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    let location = format!("{}:{}", attribute.span.line, attribute.span.column);
    if attribute.kind == AssignmentKind::TwoWay {
        errors.item_local(format!(
            "{component_name}: {location}: `{}.{}` — a deferred view (`view! {{ .. }}`) cannot be \
             the target of `<=>`; it has no writable value to read back from",
            node.type_path, attribute.name
        ));
        return;
    }
    if attribute.kind == AssignmentKind::Once {
        errors.item_local(format!(
            "{component_name}: {location}: `{}.{}` — `once!(view! {{ .. }})` is redundant: a \
             deferred view is already built once per popup-open, never resynced; write `{}: view! \
             {{ .. }}` directly",
            node.type_path, attribute.name, attribute.name
        ));
        return;
    }
    let Some(info) = table.resolve(from, &node.type_path) else {
        return;
    };
    let Some(declared_ty) = info.field_types.get(attribute.name.as_str()) else {
        return;
    };
    let (inner, _) = strip_option(declared_ty);
    let bare_name = strip_rc_wrapper(inner)
        .rsplit("::")
        .next()
        .unwrap_or(inner)
        .trim();
    if bare_name != "ViewFactory" {
        errors.registry_dependent(format!(
            "{component_name}: {location}: `{}.{}` is declared `{declared_ty}`, not `ViewFactory` \
             / `Option<ViewFactory>` — a deferred view (`view! {{ .. }}`) can only be assigned to a \
             `ViewFactory`-typed property",
            node.type_path, attribute.name
        ));
    }
}

fn check_child_vm_references(
    child: &ChildEntry,
    from: &Module,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    table: &SymbolTable,
    dynamic_modifier_context: bool,
    errors: &mut ValidationErrors,
) {
    match child {
        ChildEntry::Literal(element) => check_vm_references(
            element,
            from,
            component_name,
            vm_fields,
            table,
            None,
            dynamic_modifier_context,
            errors,
        ),
        ChildEntry::Ref(_) => {}
        ChildEntry::If {
            condition,
            then_branch,
            else_branch,
        } => {
            check_vm_expr(condition, from, component_name, vm_fields, table, errors);
            for child in then_branch.iter().chain(else_branch) {
                check_child_vm_references(
                    child,
                    from,
                    component_name,
                    vm_fields,
                    table,
                    true,
                    errors,
                );
            }
        }
        ChildEntry::Match { value, arms } => {
            check_vm_expr(value, from, component_name, vm_fields, table, errors);
            let in_row = vm_fields.values().any(|ty| *ty == FOR_ITEM);
            for arm in arms {
                // Issue #468: what the arm of a row takes out is an item of the row.
                let binding = codegen::arm_pattern_binding(&arm.pattern);
                let mut arm_fields = vm_fields.clone();
                match &binding {
                    Some(binding) if in_row => {
                        arm_fields.insert(binding, FOR_ITEM);
                    }
                    Some(binding) => {
                        arm_fields.remove(binding.as_str());
                    }
                    None => {}
                }
                for child in &arm.body {
                    check_child_vm_references(
                        child,
                        from,
                        component_name,
                        &arm_fields,
                        table,
                        true,
                        errors,
                    );
                }
            }
        }
        ChildEntry::For {
            binding,
            collection,
            body,
        } => {
            if !matches!(collection, ViewExpr::Expr(values) if is_enum_values(values)) {
                check_vm_expr(collection, from, component_name, vm_fields, table, errors);
            }
            // Issue #422: in a row, the item hides a field of the same name.
            let mut row_fields = vm_fields.clone();
            row_fields.insert(binding.as_str(), FOR_ITEM);
            for child in body {
                check_child_vm_references(
                    child,
                    from,
                    component_name,
                    &row_fields,
                    table,
                    true,
                    errors,
                );
            }
        }
    }
}

/// `#[abstract]` (docs/specs/dsl_spec.md 付録A): a pure category tag (`UIElement`/`NativeControl`/
/// `Layout`/`Shape`) cannot be instantiated directly — only named as an
/// `inherits` base, or (for a shape-composition base) as a component's own view root (see
/// `check_vm_references`'s `exempt_root_type`). An unresolvable `node.type_path` is left to
/// `check_element_value`'s own "unknown component" error, not reported again here.
fn check_not_abstract(
    node: &ElementNode,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    if table
        .resolve(from, &node.type_path)
        .is_some_and(|info| info.is_abstract)
    {
        errors.registry_dependent(format!(
            "{component_name}: `{}` is #[abstract] and cannot be instantiated directly — use a concrete subtype instead",
            node.type_path
        ));
    }
}

fn check_vm_expr(
    expr: &ViewExpr,
    from: &Module,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    match expr {
        ViewExpr::Path(path) => match path.as_slice() {
            [vm_name, field] => {
                if let Some(&ty) = vm_fields.get(vm_name.as_str())
                    && ty != FOR_ITEM
                {
                    let has_field = table
                        .resolve(from, ty)
                        .is_some_and(|info| info.fields.contains_key(field.as_str()));
                    if !has_field {
                        errors.registry_dependent(format!(
                            "{component_name}: `{vm_name}.{field}` — `{ty}` has no field `{field}`"
                        ));
                    }
                }
            }
            _ => {}
        },
        ViewExpr::Expr(expr) => check_static_view_expr(expr, component_name, vm_fields, errors),
        ViewExpr::TFluent(_, args) => {
            for (_, arg) in args {
                check_vm_expr(arg, from, component_name, vm_fields, table, errors);
            }
        }
        ViewExpr::Closure { params, body } => match body {
            ClosureBody::Expr(inner) => check_closure_expr_body(
                inner,
                params,
                from,
                component_name,
                vm_fields,
                table,
                errors,
            ),
            ClosureBody::Element(elem) => check_element_value(
                elem,
                params.first().map(String::as_str),
                from,
                component_name,
                vm_fields,
                table,
                errors,
            ),
            // A block-bodied closure (`on_*` event handlers) is ordinary Rust, not the DSL's own
            // path grammar — left unvalidated here, same as `ViewExpr::Expr`'s raw `syn::Expr`
            // above (`codegen::rewrite_view_closure_block` still resolves `vm.foo` references
            // correctly at codegen time; only this static pre-check is skipped).
            ClosureBody::Block(_) => {}
        },
        ViewExpr::Element(elem) => {
            check_element_value(elem, None, from, component_name, vm_fields, table, errors)
        }
        // Issue #162 §3.4: a deferred body validates in the *enclosing* Component's own lexical
        // scope — reusing the exact same `vm_fields`/`component_name`/`table` this call already
        // has, mirroring how `validate`'s top-level loop walks an ordinary `ViewDef`'s own
        // `lets`/root. `check_vm_references`/`check_vm_expr` recurse on their own, so a further
        // nested `DeferredView` inside this one (or an ordinary nested Component's own `view!`
        // reached through `ClosureBody::Element`/`ViewExpr::Element`) is still reached correctly.
        ViewExpr::DeferredView(deferred) => {
            for l in &deferred.body.lets {
                check_vm_references(
                    &l.element,
                    from,
                    component_name,
                    vm_fields,
                    table,
                    None,
                    false,
                    errors,
                );
            }
            match codegen::resolve_view_root_element(&deferred.body.root, None, false) {
                Some(resolved_root) => {
                    check_vm_references(
                        &resolved_root,
                        from,
                        component_name,
                        vm_fields,
                        table,
                        None,
                        false,
                        errors,
                    );
                }
                None => errors.item_local(format!(
                    "{component_name}: `context_popup: view! {{ .. }}` body must be exactly one \
                     element unless preceded only by `on_mount`/`on_unmount`/`on_update`/`let` \
                     bindings"
                )),
            }
        }
    }
}

/// View attributes must remain statically inspectable.  This deliberately accepts the concrete
/// value forms the DSL already parses (literals, arrays, enum paths and enum constructors), while
/// refusing arbitrary Rust code whose dependencies cannot be subscribed to safely.
fn check_static_view_expr(
    expr: &syn::Expr,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    errors: &mut ValidationErrors,
) {
    /// Replaces `m.label(..)`, in the row of `m`, by its arguments: the row observes the item
    /// whatever its methods read, so only the arguments are left to check.
    struct ItemCalls<'a>(&'a HashMap<&'a str, &'a str>);
    impl ItemCalls<'_> {
        /// The arguments of a chain of calls that starts at an item.
        fn arguments(&self, value: &syn::Expr) -> Option<Vec<syn::Expr>> {
            match value {
                syn::Expr::MethodCall(call) => {
                    let mut arguments = self.arguments(&call.receiver)?;
                    let own = call.args.iter();
                    arguments.extend(
                        own.filter(|argument| !matches!(argument, syn::Expr::Closure(_)))
                            .cloned(),
                    );
                    Some(arguments)
                }
                syn::Expr::Path(path) => {
                    let name = path.path.get_ident()?.to_string();
                    (self.0.get(name.as_str()) == Some(&FOR_ITEM)).then(Vec::new)
                }
                _ => None,
            }
        }
    }
    impl syn::visit_mut::VisitMut for ItemCalls<'_> {
        fn visit_expr_mut(&mut self, value: &mut syn::Expr) {
            if matches!(value, syn::Expr::MethodCall(_))
                && let Some(arguments) = self.arguments(value)
            {
                *value = syn::parse_quote! { (#(#arguments,)*) };
            }
            // The arguments of a standard macro are values like any other.
            if let syn::Expr::Macro(expression) = value
                && crate::owner_path::owner_paths_in_tokens(&expression.mac.tokens).is_empty()
                && let Some(arguments) = crate::std_macros::arguments(&expression.mac)
            {
                let arguments = arguments.into_iter().map(|argument| match argument {
                    syn::Expr::Assign(named) => *named.right,
                    argument => argument,
                });
                *value = syn::parse_quote! { (#(#arguments,)*) };
            }
            syn::visit_mut::visit_expr_mut(self, value);
        }
    }
    /// Issue #138: whether `expr` reads an owner path (`crate::owner_path` marker) — its
    /// dependencies are then the marker's, so ordinary method calls on it stay analyzable.
    fn reads_owner_path(expr: &syn::Expr) -> bool {
        !crate::owner_path::owner_paths_in_expr(expr).is_empty()
    }
    /// The branch of an `if`/`match` expression: one value.
    fn allowed_block(block: &syn::Block) -> bool {
        matches!(block.stmts.as_slice(), [syn::Stmt::Expr(value, None)] if allowed(value))
    }
    fn allowed(expr: &syn::Expr) -> bool {
        match expr {
            syn::Expr::Macro(marker) if crate::owner_path::is_owner_path_marker(marker) => true,
            // An opaque macro whose arguments name owner paths: its dependencies are those paths
            // (`check_binding_assignments` rejects one whose paths name no owner).
            syn::Expr::Macro(opaque)
                if !crate::owner_path::owner_paths_in_tokens(&opaque.mac.tokens).is_empty() =>
            {
                true
            }
            // `vm.document?.title.unwrap_or_default()`, `vm.count.to_string()`,
            // `vm.title.map(|title| title.len())`: a method chain on an owner-path value.
            syn::Expr::MethodCall(call) if reads_owner_path(&call.receiver) => {
                allowed(&call.receiver)
                    && call.args.iter().all(|argument| {
                        matches!(argument, syn::Expr::Closure(_)) || allowed(argument)
                    })
            }
            syn::Expr::Lit(_) | syn::Expr::Path(_) => true,
            syn::Expr::Array(array) => array.elems.iter().all(allowed),
            syn::Expr::Tuple(tuple) => tuple.elems.iter().all(allowed),
            syn::Expr::Paren(paren) => allowed(&paren.expr),
            syn::Expr::Group(group) => allowed(&group.expr),
            syn::Expr::Unary(unary) => allowed(&unary.expr),
            syn::Expr::Binary(binary) => allowed(&binary.left) && allowed(&binary.right),
            syn::Expr::Cast(cast) => allowed(&cast.expr),
            syn::Expr::Reference(reference) => allowed(&reference.expr),
            syn::Expr::Index(index) => allowed(&index.expr) && allowed(&index.index),
            syn::Expr::If(branch) => {
                allowed(&branch.cond)
                    && allowed_block(&branch.then_branch)
                    && branch
                        .else_branch
                        .as_ref()
                        .is_none_or(|(_, other)| allowed(other))
            }
            syn::Expr::Let(condition) => allowed(&condition.expr),
            syn::Expr::Block(block) => allowed_block(&block.block),
            syn::Expr::Match(choice) => {
                allowed(&choice.expr)
                    && choice.arms.iter().all(|arm| {
                        arm.guard.as_ref().is_none_or(|(_, guard)| allowed(guard))
                            && allowed(&arm.body)
                    })
            }
            syn::Expr::Macro(constant) if constant.mac.path.is_ident("cfg") => true,
            syn::Expr::Macro(expression) => match crate::std_macros::as_match(&expression.mac) {
                Some(choice) => allowed(&choice),
                // `ItemCalls` replaced a macro that is known by its arguments.
                None => false,
            },
            // Optional shape fields in the builtin declarations use this pure normalization
            // before constructing their enum value.
            syn::Expr::MethodCall(call) if call.method == "unwrap_or" => {
                allowed(&call.receiver) && call.args.iter().all(allowed)
            }
            syn::Expr::Struct(value) => {
                value.fields.iter().all(|field| allowed(&field.expr))
                    && value.rest.as_deref().is_none_or(allowed)
            }
            // Tuple enum variants, e.g. `GridLength::Star(1.0)`, are values rather than opaque
            // function calls. Requiring an UpperCamelCase final segment avoids accepting `foo()`.
            syn::Expr::Call(call) => match call.func.as_ref() {
                syn::Expr::Path(path) => {
                    path.path.segments.last().is_some_and(|segment| {
                        segment
                            .ident
                            .to_string()
                            .chars()
                            .next()
                            .is_some_and(char::is_uppercase)
                    }) && call.args.iter().all(allowed)
                }
                _ => false,
            },
            _ => false,
        }
    }

    let mut checked = expr.clone();
    syn::visit_mut::VisitMut::visit_expr_mut(&mut ItemCalls(vm_fields), &mut checked);
    if !allowed(&checked) {
        errors.item_local(format!(
            "{component_name}: view expression `{}` is not statically analyzable — use #[computed], an explicit prop, or split it into literal/enum/path expressions",
            quote::ToTokens::to_token_stream(expr)
        ));
    }
}

/// `ThemeMode::values()` as the collection of a `for`: the members of an enum never change, so
/// there is nothing to observe (`docs/specs/dsl_spec.md` §7).
fn is_enum_values(collection: &syn::Expr) -> bool {
    let syn::Expr::Call(call) = collection else {
        return false;
    };
    let syn::Expr::Path(function) = &*call.func else {
        return false;
    };
    call.args.is_empty()
        && function.path.segments.len() > 1
        && function
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "values")
}

/// The entry of a `for` item in `vm_fields`: a name that is in scope, of a type that validation
/// does not know. A real entry is never empty.
const FOR_ITEM: &str = "";

/// Checks a closure body (`for item in …`'s item-local expression): a reference is
/// valid if its first segment is the closure's own bound parameter (the parameter isn't a `vm_fields`-tracked
/// component/viewmodel) or a recognized `vm`-style field (checked the normal way via
/// `check_vm_expr`). Anything else is an error — see `emit_expr` in `codegen.rs` for why an
/// outer-component reference from inside a closure body would otherwise silently resolve to a
/// bogus bare identifier instead of failing to compile.
fn check_closure_expr_body(
    expr: &ViewExpr,
    params: &[String],
    from: &Module,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    let first_segment = match expr {
        ViewExpr::Path(path) => path.first(),
        ViewExpr::TFluent(_, args) => {
            for (_, arg) in args {
                check_closure_expr_body(
                    arg,
                    params,
                    from,
                    component_name,
                    vm_fields,
                    table,
                    errors,
                );
            }
            return;
        }
        // A raw `syn::Expr` (e.g. `std::rc::Rc::as_ptr(doc) as usize`, or an `on_*` handler's
        // `vm.close_tab(index)`) isn't inspected further, matching how ordinary (non-closure)
        // `Expr` values are already left unvalidated above.
        ViewExpr::Expr(_) => return,
        // The parser never produces a closure directly nested inside another closure's expression
        // body, nor a bare element there (an element-valued closure body is always
        // `ClosureBody::Element`, handled separately by `check_vm_expr`'s own `Closure` arm).
        ViewExpr::Closure { .. } | ViewExpr::Element(_) | ViewExpr::DeferredView(_) => return,
    };
    match first_segment {
        Some(first) if params.iter().any(|p| p == first) => {}
        Some(first) if vm_fields.contains_key(first.as_str()) => {
            check_vm_expr(expr, from, component_name, vm_fields, table, errors);
        }
        Some(first) => errors.item_local(format!(
            "{component_name}: closure body references `{first}`, which is neither one of the closure's own parameters (`{}`) nor a recognized field",
            params.join(", ")
        )),
        None => {}
    }
}

/// Static bare children are lowered through the effective `#[content(...)]` destination just like
/// dynamic children. Keep this check independent of any concrete type name: the field metadata
/// decides whether the destination is scalar or collection. Dynamic branch arity is checked by
/// `check_dynamic_child_hosts`; this helper covers the static/no-destination cases that would
/// otherwise reach codegen's defensive assertions.
fn check_static_content_shapes(
    node: &ElementNode,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    if let Some(info) = table.resolve(from, &node.type_path) {
        // A fully-qualified user component may be resolved through the local symbol table while
        // its external ancestor's content metadata is intentionally unavailable to this frontend
        // expansion. Defer that cross-crate/sibling case to the generated shape macro instead of
        // misclassifying it as a known no-content leaf (the inheritance-demo `LoudPanel` chain is
        // the regression case). Builtin and locally-declared unqualified components remain fully
        // decidable here.
        let content_is_external = codegen::effective_content_shape(info)
            == codegen::EffectiveContentShape::External
            && !info.is_builtin
            && info.has_view;
        let has_dynamic_child = node.children.iter().any(|child| {
            matches!(
                child,
                ChildEntry::If { .. } | ChildEntry::Match { .. } | ChildEntry::For { .. }
            )
        });
        if let Some(field) = info.content_field.as_deref().filter(|_| {
            !content_is_external
                && !node.children.is_empty()
                && (codegen::content_field_is_vec(info)
                    || codegen::effective_content_shape(info)
                        != codegen::EffectiveContentShape::Collection)
        }) {
            if node
                .attributes
                .iter()
                .any(|attribute| attribute.name == field)
            {
                errors.registry_dependent(format!(
                    "{component_name}: `{field}` of `{}` is written both by name and as a nested element; write it once",
                    node.type_path
                ));
            }
        }
        if !has_dynamic_child && !node.children.is_empty() {
            if content_is_external {
                // The external base's effective destination is checked by the generated shape
                // macro at the actual call site.
            } else {
                match info.content_field.as_deref() {
                None => errors.registry_dependent(format!(
                    "{component_name}: `{}` has bare children but no effective #[content(...)] destination",
                    node.type_path
                )),
                Some(field) => {
                    let field_ty = info
                        .field_types
                        .get(field)
                        .or_else(|| info.value_field_types.get(field))
                        .map(String::as_str)
                        .unwrap_or("<missing>");
                    let is_collection = matches!(
                        codegen::effective_content_shape(info),
                        codegen::EffectiveContentShape::Collection
                    );
                    if !is_collection && node.children.len() > 1 {
                        errors.registry_dependent(format!(
                            "{component_name}: `{}` has scalar #[content({field})] type `{field_ty}` but received {} bare children; exactly one child is allowed",
                            node.type_path,
                            node.children.len()
                        ));
                    }
                }
            }
            }
        }
    }
    for child in &node.children {
        check_static_content_shape_in_child(child, from, component_name, table, errors);
    }
}

fn check_static_content_shape_in_child(
    child: &ChildEntry,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    match child {
        ChildEntry::Literal(element) => {
            check_static_content_shapes(element, from, component_name, table, errors)
        }
        ChildEntry::If {
            then_branch,
            else_branch,
            ..
        } => {
            for child in then_branch.iter().chain(else_branch) {
                check_static_content_shape_in_child(child, from, component_name, table, errors);
            }
        }
        ChildEntry::Match { arms, .. } => {
            for arm in arms {
                for child in &arm.body {
                    check_static_content_shape_in_child(child, from, component_name, table, errors);
                }
            }
        }
        ChildEntry::For { body, .. } => {
            for child in body {
                check_static_content_shape_in_child(child, from, component_name, table, errors);
            }
        }
        ChildEntry::Ref(_) => {}
    }
}

/// Dynamic child ranges are meaningful only for an ordered content collection. A scalar
/// `#[content(content)]` / `#[content(submenu)]` cannot host `if`/`match`/`for`, because there is
/// no insertion position or retained child range to reconcile.
fn check_dynamic_child_hosts(
    node: &ElementNode,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    if node.children.iter().any(|child| {
        matches!(
            child,
            ChildEntry::If { .. } | ChildEntry::Match { .. } | ChildEntry::For { .. }
        )
    }) {
        if let Some(info) = table.resolve(from, &node.type_path) {
            let content_is_external = codegen::effective_content_shape(info)
                == codegen::EffectiveContentShape::External
                && !info.is_builtin
                && info.has_view;
            if content_is_external {
                for child in &node.children {
                    check_dynamic_child_host_in_child(child, from, component_name, table, errors);
                }
                return;
            }
            let field = info.content_field.as_deref().unwrap_or("children");
            let content_shape = codegen::effective_content_shape(info);
            let is_collection = content_shape == codegen::EffectiveContentShape::Collection;
            // Phase 2 (docs/design/runtime/ui_tree_design.md): a *scalar* `#[content(...)]` field (e.g.
            // `ContentControl`/`Window`'s `content: Rc<dyn UIElement>`) can also host `if`/`match`
            // dynamic children now — not `for` (a variable-length list can never fit one slot), and
            // only if every branch, recursively, resolves to exactly one element (no `for`
            // anywhere inside it either, and no branch with zero or multiple children) — the
            // dynamic analogue of the existing "single content field can only bind one bare child"
            // rule (`codegen.rs`'s `panics_on_multiple_bare_children_for_a_single_content_field`).
            if !is_collection && !dynamic_children_reduce_to_one_element(&node.children) {
                errors.registry_dependent(format!(
                    "{component_name}: dynamic child control flow under `{}` — `#[content({field})]` has scalar type `{}`, so every branch must resolve to exactly one element (`for` and multiple children per branch aren't allowed here; a collection-typed content field allows both, see `#[content({field})]`'s own type)",
                    node.type_path,
                    info
                        .field_types
                        .get(field)
                        .or_else(|| info.value_field_types.get(field))
                        .map(String::as_str)
                        .unwrap_or("<missing>")
                ));
            }
        }
    }
    for child in &node.children {
        check_dynamic_child_host_in_child(child, from, component_name, table, errors);
    }
}

/// Recurses into a single child entry for `check_dynamic_child_hosts` — shared by `If`'s
/// then/else branches, `Match`'s arms, and `For`'s body, so a nested `if`/`match`/`for` (Phase 1)
/// is walked into just like a top-level one instead of being silently skipped. The "does *this*
/// element's own `#[content(...)]` support dynamic children" check itself only ever needs to fire
/// once per real element (`check_dynamic_child_hosts`'s own body, above) — a region nested inside
/// another dynamic region still targets that same outer element, not a new one, so this function
/// only needs to keep walking down to find further literal elements with dynamic children of their
/// own to check.
fn check_dynamic_child_host_in_child(
    child: &ChildEntry,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    match child {
        ChildEntry::Literal(element) => {
            check_dynamic_child_hosts(element, from, component_name, table, errors)
        }
        ChildEntry::Ref(_) => {}
        ChildEntry::If {
            then_branch,
            else_branch,
            ..
        } => {
            for child in then_branch.iter().chain(else_branch) {
                check_dynamic_child_host_in_child(child, from, component_name, table, errors);
            }
        }
        ChildEntry::Match { arms, .. } => {
            for arm in arms {
                for child in &arm.body {
                    check_dynamic_child_host_in_child(child, from, component_name, table, errors);
                }
            }
        }
        ChildEntry::For { body, .. } => {
            for child in body {
                check_dynamic_child_host_in_child(child, from, component_name, table, errors);
            }
        }
    }
}

/// Phase 2: whether `children` (a dynamic branch's body — `If`'s then/else, one `Match` arm's
/// body) resolves to *exactly one element* — the shape a scalar `#[content(...)]` field's dynamic
/// region must have in every branch, recursively. `For` never qualifies (a variable-length list
/// can never be exactly one element); a nested `If`/`Match` qualifies only if *all* of its own
/// branches do too.
fn dynamic_children_reduce_to_one_element(children: &[ChildEntry]) -> bool {
    let [only] = children else {
        return false;
    };
    match only {
        ChildEntry::Literal(_) | ChildEntry::Ref(_) => true,
        ChildEntry::If {
            then_branch,
            else_branch,
            ..
        } => {
            dynamic_children_reduce_to_one_element(then_branch)
                && dynamic_children_reduce_to_one_element(else_branch)
        }
        ChildEntry::Match { arms, .. } => arms
            .iter()
            .all(|arm| dynamic_children_reduce_to_one_element(&arm.body)),
        ChildEntry::For { .. } => false,
    }
}

/// Checks every `Owner::field: value` attached-property setter (§3) on `node` and its descendants:
/// `Owner` must resolve to a known component/builtin, and that component must declare `field` as
/// an `#[attached]`-kind field. Deliberately does *not* check whether `node` is actually a
/// descendant of an `Owner` element anywhere in the tree — like WPF's own attached properties, one
/// set on an element that never ends up under a matching container is simply inert at runtime, not
/// a static error (see `ElementNode::attached`'s doc comment).
fn check_attached_properties(
    node: &ElementNode,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    // `EnvironmentScope { some_crate::name: value }` (Issue #129) reuses this same
    // `Owner::field: value` grammar for its own qualified cross-crate key overrides — `owner` is a
    // crate path, not a component/builtin type, so it must not be checked as an attached-property
    // setter here. There is no early check to run in its place either (see
    // `codegen::environment_key_type_by_name`'s own doc comment: a proc-macro cannot see whether
    // another crate exports a given macro name before real compilation runs), so this is skipped
    // entirely rather than misfiring.
    if node.type_path != "EnvironmentScope" {
        for (owner, field, _value) in &node.attached {
            match table.resolve(from, owner) {
                Some(info) if info.fields.get(field.as_str()) == Some(&FieldKind::Attached) => {}
                Some(_) => errors.registry_dependent(format!(
                    "{component_name}: `{owner}::{field}` — `{owner}` has no #[attached] property named `{field}`"
                )),
                // External (no local `TypeInfo`) — same tradeoff as `check_element_value`'s own
                // `None` arm: only legitimate on the proc-macro path
                // (`from.allows_external_builtins`), where this can't be checked without a shape
                // table at all; a genuinely wrong `Owner::field` still fails to compile, just
                // later, via `@attached_set`'s own generated dispatch.
                None if from.allows_external_builtins => {}
                None => errors.registry_dependent(format!(
                    "{component_name}: `{owner}::{field}` — `{owner}` is not a known component/builtin (missing `use`?)"
                )),
            }
        }
    }
    for child in &node.children {
        if let ChildEntry::Literal(elem) = child {
            check_attached_properties(elem, from, component_name, table, errors);
        }
    }
    for attribute in &node.attributes {
        check_attached_properties_in_expr(&attribute.value, from, component_name, table, errors);
    }
}

/// `#[shortcut(...)]` (docs/design/runtime/input_focus_design.md) only means anything on an
/// attribute that's actually `#[routed]` on this element's resolved type (same reasoning as
/// `on_click`/`on_key_down` themselves being callback-shaped, not arbitrary data) — checked here,
/// against the concrete usage site, rather than in `parse_field_def`'s per-declaration checks: a
/// shortcut is inherently a per-instance annotation (see `ast::ElementNode::attribute_shortcuts`'s
/// own doc comment for why it can't live on the field's shared `#[class]` declaration).
/// Also checks every declared key spec parses (`codegen::parse_shortcut_spec` — the same parser
/// `codegen::emit_shortcut_chord_expr` uses, so a spec that passes here is guaranteed not to panic
/// during code generation).
fn check_shortcut_attrs(
    node: &ElementNode,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    for (name, chords, _scope) in &node.attribute_shortcuts {
        match table.resolve(from, &node.type_path) {
            Some(info) if info.routed_fields.contains(name) => {}
            Some(_) => errors.registry_dependent(format!(
                "{component_name}: #[shortcut(...)] on `{}.{name}` — `{name}` is not a #[routed] attribute",
                node.type_path
            )),
            // External (no local `TypeInfo`, e.g. a builtin declared entirely in `elwindui-core`):
            // this validation genuinely cannot check "is `{name}` really `#[routed]`" without a
            // shape table — `emit_wiring`'s own external-path codegen (`build_props_macro`'s doc
            // comment on why `@set` accepts a bare callable either way) already defers exactly this
            // question to the generated `@set`/`@routed` dispatch, so there is nothing left for this
            // *earlier* validation pass to usefully reject here. A genuinely wrong assumption still
            // fails to compile, just later and with a less specific message — the same tradeoff
            // every other builtin-shape check already makes once a builtin's shape lives only in its
            // own `#[prop]` declarations.
            None => {}
        }
        for (backend, spec) in chords {
            if let Err(e) = codegen::parse_shortcut_spec(spec) {
                let backend_note = backend
                    .as_deref()
                    .map(|b| format!(" ({b})"))
                    .unwrap_or_default();
                errors.item_local(format!(
                    "{component_name}: #[shortcut] key spec `{spec}`{backend_note} on `{}.{name}`: {e}",
                    node.type_path
                ));
            }
        }
    }
    for child in &node.children {
        if let ChildEntry::Literal(elem) = child {
            check_shortcut_attrs(elem, from, component_name, table, errors);
        }
    }
    for attribute in &node.attributes {
        check_shortcut_attrs_in_expr(&attribute.value, from, component_name, table, errors);
    }
}

fn check_shortcut_attrs_in_expr(
    expr: &ViewExpr,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    match expr {
        ViewExpr::Element(elem) => check_shortcut_attrs(elem, from, component_name, table, errors),
        ViewExpr::Closure {
            body: ClosureBody::Element(elem),
            ..
        } => check_shortcut_attrs(elem, from, component_name, table, errors),
        ViewExpr::TFluent(_, args) => {
            for (_, arg) in args {
                check_shortcut_attrs_in_expr(arg, from, component_name, table, errors);
            }
        }
        // A deferred view's own nested elements still need the same structural
        // `#[shortcut(...)]`-usage check (it doesn't depend on the enclosing lexical scope) —
        // walked the same shallow (`ChildEntry::Literal`-only) way `check_shortcut_attrs` itself
        // walks an ordinary element's children.
        ViewExpr::DeferredView(deferred) => {
            for l in &deferred.body.lets {
                check_shortcut_attrs(&l.element, from, component_name, table, errors);
            }
            for child in &deferred.body.root.children {
                if let ChildEntry::Literal(elem) = child {
                    check_shortcut_attrs(elem, from, component_name, table, errors);
                }
            }
            for attribute in &deferred.body.root.attributes {
                check_shortcut_attrs_in_expr(&attribute.value, from, component_name, table, errors);
            }
        }
        ViewExpr::Path(_)
        | ViewExpr::Expr(_)
        | ViewExpr::Closure {
            body: ClosureBody::Expr(_) | ClosureBody::Block(_),
            ..
        } => {}
    }
}

/// Checks that no element specifies both `context_menu` and `context_popup` simultaneously.
fn check_context_menu_attributes(
    node: &ElementNode,
    component_name: &str,
    errors: &mut ValidationErrors,
) {
    let has_context_menu = node.attributes.iter().any(|a| a.name == "context_menu");
    let has_context_popup = node.attributes.iter().any(|a| a.name == "context_popup");
    if has_context_menu && has_context_popup {
        errors.item_local(format!(
            "{component_name}: `{}` cannot specify both `context_menu` and `context_popup` simultaneously",
            node.type_path
        ));
    }
    for child in &node.children {
        if let ChildEntry::Literal(elem) = child {
            check_context_menu_attributes(elem, component_name, errors);
        }
    }
    for attribute in &node.attributes {
        check_context_menu_attributes_in_expr(&attribute.value, component_name, errors);
    }
}

fn check_context_menu_attributes_in_expr(
    expr: &ViewExpr,
    component_name: &str,
    errors: &mut ValidationErrors,
) {
    match expr {
        ViewExpr::Element(elem) => check_context_menu_attributes(elem, component_name, errors),
        ViewExpr::Closure {
            body: ClosureBody::Element(elem),
            ..
        } => check_context_menu_attributes(elem, component_name, errors),
        ViewExpr::TFluent(_, args) => {
            for (_, arg) in args {
                check_context_menu_attributes_in_expr(arg, component_name, errors);
            }
        }
        // Same rationale as `check_shortcut_attrs_in_expr`'s own `DeferredView` arm: the
        // `context_menu`/`context_popup` mutual-exclusion rule is structural, not lexical-scope-
        // dependent, so it still applies to a popup's own nested elements.
        ViewExpr::DeferredView(deferred) => {
            for l in &deferred.body.lets {
                check_context_menu_attributes(&l.element, component_name, errors);
            }
            for child in &deferred.body.root.children {
                if let ChildEntry::Literal(elem) = child {
                    check_context_menu_attributes(elem, component_name, errors);
                }
            }
            for attribute in &deferred.body.root.attributes {
                check_context_menu_attributes_in_expr(&attribute.value, component_name, errors);
            }
        }
        ViewExpr::Path(_)
        | ViewExpr::Expr(_)
        | ViewExpr::Closure {
            body: ClosureBody::Expr(_) | ClosureBody::Block(_),
            ..
        } => {}
    }
}

fn check_attached_properties_in_expr(
    expr: &ViewExpr,
    from: &Module,
    component_name: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    match expr {
        ViewExpr::Element(elem) => {
            check_attached_properties(elem, from, component_name, table, errors)
        }
        ViewExpr::Closure {
            body: ClosureBody::Element(elem),
            ..
        } => check_attached_properties(elem, from, component_name, table, errors),
        ViewExpr::TFluent(_, args) => {
            for (_, arg) in args {
                check_attached_properties_in_expr(arg, from, component_name, table, errors);
            }
        }
        // Same rationale as `check_shortcut_attrs_in_expr`'s own `DeferredView` arm.
        ViewExpr::DeferredView(deferred) => {
            for l in &deferred.body.lets {
                check_attached_properties(&l.element, from, component_name, table, errors);
            }
            for child in &deferred.body.root.children {
                if let ChildEntry::Literal(elem) = child {
                    check_attached_properties(elem, from, component_name, table, errors);
                }
            }
            for attribute in &deferred.body.root.attributes {
                check_attached_properties_in_expr(
                    &attribute.value,
                    from,
                    component_name,
                    table,
                    errors,
                );
            }
        }
        ViewExpr::Path(_)
        | ViewExpr::Expr(_)
        | ViewExpr::Closure {
            body: ClosureBody::Expr(_) | ClosureBody::Block(_),
            ..
        } => {}
    }
}

/// Checks a `Type { attr: value, .. }` element used as a value — either a closure body
/// (`render_content: |param| Type { .. }`, `param` is `Some`) or an ordinary named-slot attribute
/// value (`menu_bar: MenuBar { .. }`, `param` is `None`). `Type` must resolve to an in-scope
/// component, and every one of its required `#[param]`-shaped fields must be satisfiable by a
/// matching attribute, by a `children`-named field (filled from `elem`'s bare nested children,
/// whatever their count), or — mirroring
/// `emit_construction`'s own positional fallback (e.g. `MenuBarItem`'s single nested `Menu`) — by
/// an available bare child. Anything left over is reported here instead of `panic!`ing deep in
/// codegen.
fn check_element_value(
    elem: &ElementNode,
    param: Option<&str>,
    from: &Module,
    component_name: &str,
    vm_fields: &HashMap<&str, &str>,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    match table.resolve(from, &elem.type_path) {
        Some(info) => {
            if info.is_abstract {
                errors.registry_dependent(format!(
                    "{component_name}: `{}` is #[abstract] and cannot be instantiated directly — use a concrete subtype instead",
                    elem.type_path
                ));
                return;
            }
            let mut next_positional_child = 0usize;
            for (name, _) in &info.param_fields {
                if name == "children" {
                    continue;
                }
                let has_attr = elem
                    .attributes
                    .iter()
                    .any(|attribute| &attribute.name == name);
                if has_attr {
                    continue;
                }
                if next_positional_child < elem.children.len() {
                    next_positional_child += 1;
                    continue;
                }
                errors.registry_dependent(format!(
                    "{component_name}: `{}` is missing required attribute `{name}`",
                    elem.type_path
                ));
            }
        }
        // External (no local `TypeInfo`, e.g. a builtin declared entirely in `elwindui-core`): only
        // legitimate on `from.allows_external_builtins` (a proc-macro-built module — see that
        // field's own doc comment). This validation genuinely cannot check is_abstract-ness or
        // required-attribute completeness without a shape table, the same tradeoff
        // `emit_external_construction`/`check_shortcut_attrs` already make — a genuinely wrong
        // reference still fails to compile, just later, via `elwindui::ui::{Name}::new()` itself.
        // On the DSL text path (`allows_external_builtins == false`), no such escape hatch
        // exists — every type there must resolve through `table`, so `None` still means a typo.
        None if from.allows_external_builtins => {}
        None => errors.registry_dependent(format!(
            "{component_name}: `{}` is an unknown or out-of-scope component — add a `use` for it",
            elem.type_path
        )),
    }
    for attribute in &elem.attributes {
        let value = &attribute.value;
        match param {
            Some(param) => check_closure_expr_body(
                value,
                std::slice::from_ref(&param.to_string()),
                from,
                component_name,
                vm_fields,
                table,
                errors,
            ),
            None => check_vm_expr(value, from, component_name, vm_fields, table, errors),
        }
    }
    for child in &elem.children {
        if let ChildEntry::Literal(literal) = child {
            check_vm_references(
                literal,
                from,
                component_name,
                vm_fields,
                table,
                None,
                false,
                errors,
            );
        }
    }
}

/// Checks `component X inherits Base { .. }` (docs/specs/dsl_spec.md §3): `Base` must resolve, then
/// branches on what kind of base it is:
/// - `X` itself is a hand-written virtual builtin (`codegen::is_virtual_builtin` —
///   `VerticalLayout`/`HorizontalLayout`/`TextBlock`/`Control`/`Grid`/`Shape`): unconditionally
///   allowed regardless of `Base`'s own shape. A virtual builtin is constructed entirely by
///   `codegen::build_virtual_value`'s per-type-name `match`, never through a `view` — it's
///   structurally incapable of having one, so none of the `view`-based checks below apply (this is
///   what lets `Layout` carry a real `children: UIElementCollection` field — see that component's
///   own `#[class]` doc comment — without breaking `VerticalLayout`/`HorizontalLayout`/
///   `Grid`'s own `inherits Layout`).
/// - A pure, field-less category tag (`base_info.effective_fields.is_empty() && !has_view` — e.g.
///   `UIElement`/`NativeControl`/`TextBlock` themselves): nothing to delegate to structurally, so
///   unconditionally allowed. `NativeControl` alone additionally requires `X`'s
///   structurally-inferred `is_native` (see `codegen::build_symbol_table`'s `resolve_is_native`) —
///   `inherits NativeControl` doesn't itself *determine* nativeness, every other category tag
///   imposes no further requirement.
/// - A native-backed leaf that *does* carry real fields (`has_view == false && is_native == true`,
///   e.g. `Button`/`Window`) — falls through to the same "`X`'s own `view` root must literally
///   construct `Base`" check as the shape-composition case below (this is how a hand-written
///   native host like `Window` gets inherited — `codegen`'s `host_composition_base` resolution;
///   docs/design/runtime/ui_tree_design.md).
/// - A primitive shape family with no `view` of its own (`has_view == false`, has real fields,
///   e.g. `Control`/`Rectangle`) — unchanged from before real field inheritance: `X` must have its
///   own `view` whose root element is literally `Base` (the shape-composition use case,
///   `codegen::resolve_view_for` doesn't attempt to auto-synthesize this one). Fields are now
///   inherited automatically either way (`X` no longer needs to redeclare `Base`'s fields to
///   forward them).
/// - A logical component with its own `view` (`has_view == true`, builtin or user-defined) — `X`'s
///   `view` is now optional (omitted: inherits `Base`'s template wholesale, WinUI3-style — see
///   `codegen::resolve_view_for`); if present, no constraint on its root element (a full template
///   override, unlike the primitive-shape case above).
fn validate_inherits(
    from: &Module,
    c: &ComponentDef,
    base: &str,
    modules: &[Module],
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    let Some(base_info) = table.resolve(from, base) else {
        // External (no local `TypeInfo`, e.g. a builtin declared entirely in `elwindui-core`): the
        // deeper checks below (sealed, category-tag exemptions, "`X`'s own `view` root must
        // construct `base`") all need `base_info`, which isn't available. For the proc-macro path
        // this loses nothing real — `component_frontend.rs` already requires every
        // `#[elwindui::component]` struct to carry exactly one `body: view! { .. }` field, so the
        // "has its own view" check this function's deepest fallback performs is structurally
        // guaranteed to pass regardless of `base` — and a genuinely `#[sealed]` base still fails to
        // compile on its own, via `#[class]`'s own inherit-macro mechanism (a sealed class emits no
        // `__elwindui_inherit_*!` trio, so naming it as `inherits = ..` fails with "macro not found"
        // rather than silently succeeding). The DSL module path (where a component may
        // legitimately have no `view` of its own, relying on an inherited template) loses real
        // checking here — accepted since that whole path is being phased out (`examples/notepad` is
        // its only remaining user, migrating to `#[component]` — see
        // `docs/status/implementation_status.md`), not extended with new capability.
        return;
    };

    if base_info.sealed {
        errors.registry_dependent(format!(
            "{}: inherits `{base}`, but `{base}` is #[sealed] and cannot be inherited from",
            c.name
        ));
        return;
    }

    // A hand-written virtual builtin (`TypeInfo::is_virtual_builtin` — `VerticalLayout`/
    // `HorizontalLayout`/`TextBlock`/`Control`/`Grid`/`Shape`) is constructed entirely by
    // `codegen::build_virtual_value`'s own field-driven construction, never through a `view` — it's
    // structurally incapable of having one (`#[embedded]` with no `Item::View`). The "`X`'s own
    // `view` root must literally construct `Base`" shape-composition contract below therefore
    // doesn't apply to it, regardless of whether `Base` (e.g. `Layout`, once it carries a real
    // `children: UIElementCollection` field) happens to have fields of its own.
    if table
        .resolve(from, &c.name)
        .is_some_and(|i| i.is_virtual_builtin)
    {
        return;
    }

    // The three root category tags of the whole class hierarchy
    // (docs/design/runtime/ui_tree_design.md) — `UIElement` (the root), and its two immediate
    // abstract branches `Layout`/`NativeControl` — are never themselves a `view`'s root anywhere
    // (structurally: nothing
    // meaningfully "is" a bare `UIElement`/`Layout`/`NativeControl`, as opposed to some concrete
    // leaf/container beneath them), so inheriting one directly requires no evidence of a `view`
    // constructing it. This is a closed, stable set by construction — there is exactly one
    // `UIElement` root and exactly two immediate category branches beneath it — unlike
    // `is_virtual_builtin`'s own set (which grows with every new concrete virtual builtin), so
    // naming them explicitly here doesn't reintroduce the kind of per-widget hardcoding this
    // module was refactored to avoid. Not just `#[abstract]` (also true of `Shape`, which *is*
    // legitimately used as a view root by `Rectangle`/`Ellipse` and so must NOT be exempted here —
    // nor "has no fields of its own", the old proxy this used before `UIElement` grew real common
    // properties like `margin`/`width`/`height`, which broke exactly this way). `NativeControl`
    // alone carries one extra obligation: the inheritor must actually resolve as `is_native` (a
    // real backend handle exists) — every other category tag imposes no further requirement on
    // its own.
    if matches!(base, "UIElement" | "Layout" | "NativeControl") && !base_info.has_view {
        if base == "NativeControl" {
            let is_native = table
                .resolve(from, &c.name)
                .is_some_and(|info| info.is_native);
            if !is_native {
                errors.registry_dependent(format!(
                    "{}: inherits `NativeControl`, but its `view` root isn't itself native (or no \
                     `view` exists) — `NativeControl` is only a category tag for genuinely \
                     native-backed components",
                    c.name
                ));
            }
        }
        return;
    }

    if base_info.has_view {
        // A logical component base: `X`'s own `view`, if any, is a full template override — no
        // root-element constraint (unlike the primitive-shape case below).
        return;
    }

    // A primitive shape family (`has_view == false`, not native): `X` must have its own `view` —
    // Phase 0's implicit-composition sugar (docs/design/runtime/ui_tree_design.md) means that `view`'s
    // body is always implicitly `base`'s own attributes/children directly (no wrapper element to
    // check the shape of anymore); a virtual-builtin base has no `view` of its own to fall back to
    // as a template, so `X` must still declare one.
    // A component that has no view either is not a shape: there is nothing to compose over.
    let is_component_without_view = !base_info.is_virtual_builtin && !base_info.is_native;
    let has_own_view = modules
        .iter()
        .flat_map(|m| &m.items)
        .any(|item| matches!(item, Item::View(v) if v.target == c.name));
    if !has_own_view && !is_component_without_view {
        errors.item_local(format!(
            "{}: inherits `{base}`, but has no `view {}` — a component inheriting a shape \
             primitive with no `view` of its own must declare one composing over `{base}`",
            c.name, c.name
        ));
    }
}

/// Checks field-level `inherits` overrides (§3): a field this component redeclares that's already
/// present on `base` (its effective, recursively-flattened field list) must either match kind
/// exactly and be `#[computed]` with `#[override]` (an intentional override — codegen's
/// `resolve_effective_fields`/`resolve_effective_methods` shadow-copies `base`'s original body
/// under `__base_name`, reachable via `base::name(...)`), or not be redeclared at all (it's already
/// inherited — remove the redeclaration). Also checks `#[overrides] fn` methods the same way
/// against `base`'s effective `#[overridable]` methods.
fn validate_field_overrides(
    from: &Module,
    c: &ComponentDef,
    base: &str,
    table: &SymbolTable,
    errors: &mut ValidationErrors,
) {
    if base == "NativeControl" {
        return;
    }
    let Some(base_info) = table.resolve(from, base) else {
        return;
    };

    for f in &c.fields {
        let Some(&base_kind) = base_info.fields.get(f.name.as_str()) else {
            continue;
        };
        if base_kind != f.kind {
            errors.registry_dependent(format!(
                "{}.{}: redeclares a field already inherited from `{base}` with a different kind \
                 ({:?} here, {:?} in `{base}`) — an inherited field's kind can't change",
                c.name, f.name, f.kind, base_kind
            ));
        } else if f.kind != FieldKind::Computed {
            errors.registry_dependent(format!(
                "{}.{}: is already inherited from `{base}` — remove the redeclaration",
                c.name, f.name
            ));
        } else {
            errors.registry_dependent(format!(
                "{}.{}: is inherited as #[computed] from `{base}` — add #[overrides] to intentionally override it",
                c.name, f.name
            ));
        }
    }

    let base_virtual_methods: HashMap<&str, &crate::ast::MethodDef> = base_info
        .effective_methods
        .iter()
        // An override can be overridden again.
        .filter(|m| m.is_virtual || m.is_override)
        .map(|m| (m.name.as_str(), m))
        .collect();
    for m in &c.methods {
        if !m.is_override {
            continue;
        }
        let Some(base_method) = base_virtual_methods.get(m.name.as_str()) else {
            // One of another crate, which only rustc knows.
            if base_info.deferred_constructor {
                continue;
            }
            errors.registry_dependent(format!(
                "{}: #[overrides] fn {} has no matching #[overridable] method named `{}` on `{base}`",
                c.name, m.name, m.name
            ));
            continue;
        };
        let same_params = m.params.len() == base_method.params.len()
            && m.params
                .iter()
                .zip(base_method.params.iter())
                .all(|((_, ty), (_, base_ty))| {
                    quote::quote!(#ty).to_string() == quote::quote!(#base_ty).to_string()
                });
        let same_return = match (&m.return_ty, &base_method.return_ty) {
            (Some(ty), Some(base_ty)) => {
                quote::quote!(#ty).to_string() == quote::quote!(#base_ty).to_string()
            }
            (None, None) => true,
            _ => false,
        };
        if !same_params || !same_return {
            errors.registry_dependent(format!(
                "{}: #[overrides] fn {} has a different signature than `{base}`'s #[overridable] fn {}",
                c.name, m.name, m.name
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test-only replacement for the old DSL text frontend's `parser::parse_module`, for a single
    /// current-syntax component (`struct Name { ..fields.., body: view! { .. } }`, no
    /// `#[elwindui::component(...)]` attribute of its own — `base` supplies what that attribute's
    /// own `inherits Base` argument used to).
    fn component_module(base: Option<&str>, struct_src: &str) -> Module {
        crate::test_module(&[(base, struct_src, None)]).expect("should build")
    }

    /// `#[embedded]`/`#[native]` (`ComponentDef::embedded`/`.native`) have no current-syntax
    /// spelling at all — `component_frontend.rs`'s real frontend never recognizes either attribute
    /// name (see that struct field's own doc comment in `ast.rs`). A test that specifically exists
    /// to check `#[native]`-gated validation logic has to build its `ComponentDef` by hand instead
    /// of parsing it from any DSL text (old or new) — the same reasoning `testdata.rs` already uses
    /// for the 25 real builtins.
    fn module_with_component(component: ComponentDef, view: Option<crate::ast::ViewDef>) -> Module {
        let mut items = vec![Item::Component(component)];
        if let Some(view) = view {
            items.push(Item::View(view));
        }
        Module {
            path: Vec::new(),
            uses: Vec::new(),
            items,
            ..Default::default()
        }
    }

    /// Actions can't be declared in the DSL text form's `viewmodel` (only `#[observable]`/
    /// `#[computed]` can) — a viewmodel with an action is always built via the Rust-native
    /// `attr_frontend` frontend, same as the real `#[elwindui::viewmodel]` macro. `path:
    /// Vec::new()` matches the DSL's own crate-root placement, so a plain `vm: NotepadViewModel`
    /// reference elsewhere resolves against it exactly the same way.
    fn viewmodel_module_from_rust(src: &str) -> Module {
        let item_mod: syn::ItemMod = syn::parse_str(src).expect("mod should parse as valid Rust");
        let def = crate::attr_frontend::viewmodel_def_from_item_mod(&item_mod)
            .expect("should build a ViewModelDef");
        Module {
            path: Vec::new(),
            uses: Vec::new(),
            items: vec![Item::ViewModel(def)],
            ..Default::default()
        }
    }

    #[test]
    fn accepts_notepad_modules() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod notepad_view_model {
                struct NotepadViewModel {
                    #[observable(default = String::new())]
                    content: String,
                }

                impl NotepadViewModel {
                    fn save(&self) {}
                }
            }
        "#,
        );
        let window_src = r#"
        struct NotepadWindow {
            #[bindable]
            vm: std::rc::Rc<NotepadViewModel>,
            body: view! {
                TextArea { text <=> vm.content }
            },
        }
        "#;
        let modules: Vec<_> = [
            viewmodel_module,
            component_module(Some("Window"), window_src),
        ]
        .into_iter()
        .chain(crate::test_builtin_modules())
        .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    #[test]
    fn rejects_bind_to_unknown_field() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod vm_mod {
                struct Vm {
                    #[observable(default = String::new())]
                    content: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct Window2 {
            #[bindable]
            vm: std::rc::Rc<Vm>,
            body: view! {
                Window { TextArea { text <=> vm.does_not_exist } }
            },
        }
        "#;
        let modules: Vec<_> = [viewmodel_module, component_module(None, window_src)]
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("does_not_exist")));
    }

    #[test]
    fn accepts_bindable_field_whose_type_is_a_viewmodel() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod vm_mod {
                struct Vm {
                    #[observable(default = String::new())]
                    content: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct Window2 {
            #[bindable]
            vm: std::rc::Rc<Vm>,
            body: view! {
                TextBlock { text: "x" }
            },
        }
        "#;
        let modules = vec![
            viewmodel_module,
            component_module(Some("Window"), window_src),
        ];
        assert_eq!(validate(&modules), Ok(()));
    }

    /// `#[bindable]` (§7.2) is exclusively for viewmodel injection — a `#[bindable]` field whose
    /// type resolves to a plain `component` (not a `viewmodel`) is a mistake this can actually catch
    /// (unlike the cross-macro-boundary case, where the type isn't resolvable at all and the marker
    /// must be trusted — see the check's own doc comment in this file).
    #[test]
    fn rejects_bindable_field_whose_type_is_not_a_viewmodel() {
        let module = crate::test_module(&[
            (
                None,
                r#"
                struct NotAViewModel {
                    #[param]
                    label: String,
                    body: view! { TextBlock { text: label } },
                }
                "#,
                None,
            ),
            (
                None,
                r#"
                struct Window2 {
                    #[bindable]
                    thing: std::rc::Rc<NotAViewModel>,
                    body: view! { Window { NotAViewModel { label: "x" } } },
                }
                "#,
                None,
            ),
        ])
        .expect("should build");
        let modules = vec![module];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("isn't a `viewmodel`")),
            "errs: {errs:?}"
        );
    }

    /// `vm.documents` / `vm.save` / `vm.save_can_execute` — the shape `examples/notepad`'s
    /// `notepad_window.rs` actually uses against a `NotepadViewModel` defined elsewhere (not in
    /// this same slice of parsed modules) — must validate cleanly. An action (`save`) resolves
    /// through the exact same 2-segment `[vm_name, field]` check as any other viewmodel field —
    /// there's no separate `Command`-wrapper form to validate.
    #[test]
    fn accepts_valid_vm_field_and_command_references() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod notepad_view_model {
                struct NotepadViewModel {
                    #[observable(default = String::new())]
                    documents: String,

                    #[computed(expr = true)]
                    save_can_execute: bool,
                }

                impl NotepadViewModel {
                    fn save(&self) {}
                }
            }
        "#,
        );
        let window_src = r#"
        struct NotepadWindow {
            #[param]
            #[inject]
            vm: NotepadViewModel,
            body: view! {
                title: vm.documents
                Button {
                    text: t!("save-label")
                    on_click: vm.save
                    enabled: vm.save_can_execute
                }
            },
        }
        "#;
        let modules = vec![
            viewmodel_module,
            component_module(Some("Window"), window_src),
        ];
        assert_eq!(validate(&modules), Ok(()));
    }

    #[test]
    fn rejects_reference_to_unknown_vm_field() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod vm_mod {
                struct Vm {
                    #[observable(default = String::new())]
                    content: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct Window3 {
            #[param]
            #[inject]
            vm: Vm,
            body: view! { Window { TextBlock { text: vm.no_such_field } } },
        }
        "#;
        let modules = vec![viewmodel_module, component_module(None, window_src)];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("no_such_field")),
            "errors: {errs:?}"
        );
    }

    /// An unknown action reference (`vm.no_such_command`, a bare path since actions no longer have
    /// a separate `.execute()` form) is rejected by the same 2-segment `[vm_name, field]` check
    /// `rejects_reference_to_unknown_vm_field` already covers for ordinary fields.
    #[test]
    fn rejects_reference_to_unknown_vm_command() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod vm_mod {
                struct Vm {
                    #[observable(default = String::new())]
                    content: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct Window4 {
            #[param]
            #[inject]
            vm: Vm,
            body: view! { Window { Button { text: "x", on_click: vm.no_such_command } } },
        }
        "#;
        let modules = vec![viewmodel_module, component_module(None, window_src)];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("no_such_command")),
            "errors: {errs:?}"
        );
    }

    /// Simulates a Rust-authored viewmodel (`#[elwindui::viewmodel] mod some_vm_mod { struct Vm {..} }`,
    /// real path `["some_vm_mod"]` — see `attr_frontend.rs`/`lib.rs::compile_dir_with_extra_viewmodels`)
    /// referenced by bare name only from a window module, with no `use` bringing it into scope.
    /// Even though a type named `Vm` exists somewhere in the compilation unit, it isn't visible from
    /// the window module's own scope, so this must be a validation error — the same "cannot find type"
    /// Rust itself reports for a missing `use` (this is the exact class of bug
    /// `examples/notepad/src/ui/notepad_window.rs`'s stale `use elwindui::viewmodel::NotepadViewModel;`
    /// used to hide: that `use` didn't resolve to anything real, yet the old flat, path-blind lookup
    /// let the reference through anyway).
    #[test]
    fn rejects_reference_to_a_type_in_a_different_real_module_without_a_use() {
        let mut vm_module = viewmodel_module_from_rust(
            r#"
            mod some_vm_mod {
                struct Vm {
                    #[observable(default = String::new())]
                    content: String,
                }
            }
            "#,
        );
        vm_module.path = vec!["some_vm_mod".to_string()];
        let window_src = r#"
        struct Window6 {
            #[param]
            #[inject]
            vm: Vm,
            body: view! { Window { TextArea { text: vm.content } } },
        }
        "#;
        let modules = vec![vm_module, component_module(None, window_src)];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("not in scope")),
            "errors: {errs:?}"
        );
    }

    /// The same cross-module setup as above, but with the real path actually `use`d — must resolve
    /// cleanly, exactly like real Rust once the right `use` is in place.
    #[test]
    fn accepts_reference_to_a_type_in_a_different_real_module_when_used() {
        let mut vm_module = viewmodel_module_from_rust(
            r#"
            mod some_vm_mod {
                struct Vm {
                    #[observable(default = String::new())]
                    content: String,
                }
            }
            "#,
        );
        vm_module.path = vec!["some_vm_mod".to_string()];
        let window_src = r#"
        struct Window7 {
            #[param]
            #[inject]
            vm: Vm,
            body: view! { TextArea { text: vm.content } },
        }
        "#;
        let mut window_module = component_module(Some("Window"), window_src);
        window_module.uses.push(crate::ast::UseDecl {
            path: vec![
                "crate".to_string(),
                "some_vm_mod".to_string(),
                "Vm".to_string(),
            ],
        });
        let modules = vec![vm_module, window_module];
        assert_eq!(validate(&modules), Ok(()));
    }

    /// `render_content: |doc| Nonexistent { .. }` — the target must resolve via `SymbolTable`
    /// exactly like a `#[param]` field's type does (`find_vm_fields`), not `panic!` deep inside
    /// `emit_construction`'s codegen-time fallback.
    #[test]
    fn rejects_render_content_targeting_unknown_component() {
        let vm_module = viewmodel_module_from_rust(
            r#"
            mod doc_mod {
                struct Doc {
                    #[observable(default = String::new())]
                    documents: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct Window8 {
            #[param]
            #[inject]
            vm: Doc,
            body: view! {
                Window {
                    TabView {
                        tabs: vm.documents
                        render_content: |doc| Nonexistent { x: doc }
                        selected: vm.documents
                    }
                }
            },
        }
        "#;
        let modules = vec![vm_module, component_module(None, window_src)];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("Nonexistent")),
            "errors: {errs:?}"
        );
    }

    /// `render_content`'s target component must get every one of its `#[param]`-shaped fields —
    /// otherwise `emit_construction`'s generated `Target::new(...)` call is missing an argument.
    #[test]
    fn rejects_render_content_missing_required_attribute() {
        let vm_module = viewmodel_module_from_rust(
            r#"
            mod doc_mod {
                struct Doc {
                    #[observable(default = String::new())]
                    documents: String,
                }
            }
            "#,
        );
        let document_view_src = r#"
        struct DocumentView {
            #[param]
            #[inject]
            doc: Doc,
        }
        "#;
        let window_src = r#"
        struct Window9 {
            #[param]
            #[inject]
            vm: Doc,
            body: view! {
                Window {
                    TabView {
                        tabs: vm.documents
                        render_content: |doc| DocumentView { }
                        selected: vm.documents
                    }
                }
            },
        }
        "#;
        let modules = vec![
            vm_module,
            component_module(None, document_view_src),
            component_module(None, window_src),
        ];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("missing required attribute") && e.contains("doc")),
            "errors: {errs:?}"
        );
    }

    /// A closure body may only reference its own bound parameter — a reference to some other,
    /// unrelated name would resolve to a bogus bare identifier under `EmitMode::Construction`
    /// rather than the enclosing component's actual field, so it must be a validation error
    /// instead of a silent miscompile (see `emit_tabview_resync`'s doc comment in `codegen.rs`).
    #[test]
    fn rejects_closure_body_referencing_unrelated_name() {
        let vm_module = viewmodel_module_from_rust(
            r#"
            mod doc_mod {
                struct Doc {
                    #[observable(default = String::new())]
                    documents: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct Window10 {
            #[param]
            #[inject]
            vm: Doc,
            body: view! {
                Window {
                    TabView {
                        tabs: vm.documents
                        render_label: |doc| other_thing.file_name
                        selected: vm.documents
                    }
                }
            },
        }
        "#;
        let modules = vec![vm_module, component_module(None, window_src)];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("other_thing")),
            "errors: {errs:?}"
        );
    }

    /// The `for` item passthrough case (`doc: doc`) must validate cleanly.
    #[test]
    fn accepts_well_formed_render_content() {
        let doc_module = viewmodel_module_from_rust("mod doc_mod { struct Doc {} }");
        let documents_module = viewmodel_module_from_rust(
            r#"
            mod documents_mod {
                struct Documents {
                    #[observable(default = Vec::new())]
                    documents: Vec<std::rc::Rc<Doc>>,
                }
            }
            "#,
        );
        let document_view_src = r#"
        struct DocumentView {
            #[param]
            #[inject]
            doc: std::rc::Rc<Doc>,
        }
        "#;
        let window_src = r#"
        struct Window11 {
            #[param]
            #[inject]
            vm: Documents,
            body: view! {
                TabView {
                    for doc in vm.documents {
                        TabViewItem { DocumentView { doc: doc } }
                    }
                }
            },
        }
        "#;
        let modules = vec![
            doc_module,
            documents_module,
            component_module(None, document_view_src),
            component_module(Some("Window"), window_src),
        ];
        assert_eq!(validate(&modules), Ok(()));
    }

    /// `inherits`'s shape-composition use case (docs/specs/dsl_spec.md §3, docs/design/runtime/ui_tree_design.md): a component
    /// inheriting a primitive shape family with no `view` of its own must have its own `view`, whose
    /// body is always implicitly `Shape`'s own attributes/children (Phase 0's implicit-composition
    /// sugar — no `Shape { .. }` wrapper written) — `fill` is inherited from `Rectangle`
    /// automatically, with no redeclaration needed, and `corner_style` is `RoundedPanel`'s own
    /// genuinely new field.
    #[test]
    fn accepts_component_inheriting_a_shape_primitive_via_implicit_composition() {
        let src = r#"
        struct RoundedPanel {
            #[param]
            corner_style: Option<String>,
            body: view! {
                kind: elwindui_core::ui::ShapeKind::RoundedRect { corner_radius: 4.0 }
                fill: fill
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("Shape"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// `#[abstract]` (docs/specs/dsl_spec.md 付録A): `Shape` is a pure category tag that `Rectangle`/
    /// `Ellipse` shape-compose over — using it directly as a view root *without* declaring
    /// `inherits Shape` is not legitimate composition, so it's rejected the same as any other bare
    /// use (unlike `accepts_component_inheriting_a_shape_primitive_via_implicit_composition`, which
    /// *does* declare `inherits Shape` and must keep working).
    #[test]
    fn rejects_abstract_component_used_as_a_bare_view_root_without_inherits() {
        let src = r#"
        struct Foo {
            body: view! {
                Shape { kind: elwindui_core::ui::ShapeKind::Oval }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("Shape") && e.contains("abstract")),
            "errors: {errs:?}"
        );
    }

    /// Same rule, but for a nested (non-root) use — `NativeControl` (another `#[abstract]` category
    /// tag) written as a bare child inside an ordinary container.
    #[test]
    fn rejects_abstract_component_used_as_a_nested_child() {
        let src = r#"
        struct Foo {
            body: view! {
                VerticalLayout {
                    NativeControl { }
                }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("NativeControl") && e.contains("abstract")),
            "errors: {errs:?}"
        );
    }

    /// A component body may still use an inherited shape as its composition root, but a nested
    /// bare child must have an effective `#[content(...)]` destination. `Shape` deliberately has
    /// none, so the generic metadata-driven validator diagnoses the child before codegen.
    ///
    /// Previous Phase 0 behavior allowed this invalid shape to reach codegen; it is now diagnosed
    /// before lowering under the metadata-driven content contract.
    #[test]
    fn rejects_bare_child_with_no_effective_content_destination() {
        let src = r#"
        struct RoundedPanel {
            #[param]
            corner_style: Option<String>,
            body: view! {
                VerticalLayout { }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("Shape"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).expect_err("Shape has no content destination");
        assert!(
            errors
                .iter()
                .any(|error| error.contains("no effective #[content(...)]")),
            "errors: {errors:?}"
        );
    }

    /// Phase 2 (docs/design/runtime/ui_tree_design.md): a scalar `#[content(...)]` field (`ContentControl`'s
    /// `content: Rc<dyn UIElement>`) can host `if`/`match` dynamic children now, but never `for` — a
    /// variable-length list can never fit a single-value slot.
    #[test]
    fn rejects_for_under_a_scalar_content_field() {
        let vm_module = viewmodel_module_from_rust(
            r#"
            mod dynamic_view_model_mod {
                struct DynamicViewModel {
                    #[observable(default = Vec::new())]
                    items: Vec<String>,
                }
            }
            "#,
        );
        let host_src = r#"
        struct DynamicHost {
            #[param]
            #[inject]
            vm: DynamicViewModel,
            body: view! {
                for item in vm.items { TextBlock { text: item } }
            },
        }
        "#;
        let modules: Vec<_> = [
            vm_module,
            component_module(Some("ContentControl"), host_src),
        ]
        .into_iter()
        .chain(crate::test_builtin_modules())
        .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("scalar type") && e.contains("ContentControl")),
            "errors: {errs:?}"
        );
    }

    /// A scalar content field's `if` is only valid when *both* branches resolve to exactly one
    /// element — a branch with two bare children has nowhere for the second one to go.
    #[test]
    fn rejects_multiple_children_in_one_branch_under_a_scalar_content_field() {
        let vm_module = viewmodel_module_from_rust(
            r#"
            mod dynamic_view_model_mod2 {
                struct DynamicViewModel {
                    #[observable(default = true)]
                    show_a: bool,
                }
            }
            "#,
        );
        let host_src = r#"
        struct DynamicHost {
            #[param]
            #[inject]
            vm: DynamicViewModel,
            body: view! {
                if vm.show_a {
                    TextBlock { text: "a" }
                    TextBlock { text: "a2" }
                } else {
                    TextBlock { text: "b" }
                }
            },
        }
        "#;
        let modules: Vec<_> = [
            vm_module,
            component_module(Some("ContentControl"), host_src),
        ]
        .into_iter()
        .chain(crate::test_builtin_modules())
        .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("scalar type") && e.contains("ContentControl")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn rejects_multiple_static_children_under_control_scalar_content() {
        let src = r#"
        struct Foo {
            body: view! {
                Control {
                    TextBlock { text: "a" }
                    TextBlock { text: "b" }
                }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).expect_err("Control has scalar visual_root content");
        assert!(
            errors
                .iter()
                .any(|error| error.contains("scalar #[content(visual_root)]")
                    && error.contains("Control")),
            "errors: {errors:?}"
        );
    }

    #[test]
    fn rejects_zero_child_branch_under_control_scalar_content() {
        let vm_module = viewmodel_module_from_rust(
            r#"
            mod dynamic_view_model_mod_control_empty {
                struct DynamicViewModel {
                    #[observable(default = true)]
                    show_a: bool,
                }
            }
            "#,
        );
        let host_src = r#"
        struct DynamicHost {
            #[param]
            #[inject]
            vm: DynamicViewModel,
            body: view! {
                if vm.show_a {
                } else {
                    TextBlock { text: "b" }
                }
            },
        }
        "#;
        let modules: Vec<_> = [vm_module, component_module(Some("Control"), host_src)]
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).expect_err("empty scalar branch must be rejected");
        assert!(
            errors
                .iter()
                .any(|error| error.contains("scalar type") && error.contains("Control")),
            "errors: {errors:?}"
        );
    }

    /// Redeclaring a field already inherited from a non-`NativeControl` base (without
    /// `#[computed]`+`#[override]`) is an error — real field inheritance means it's already
    /// available via `self`, so redeclaring it is either a mistake or dead weight.
    #[test]
    fn rejects_redeclaring_an_inherited_field() {
        let src = r#"
        struct RoundedPanel {
            #[param]
            fill: Option<String>,
            body: view! {
                Shape { kind: elwindui_core::ui::ShapeKind::RoundedRect { corner_radius: 4.0 }, fill: fill }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("Shape"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("already inherited")),
            "errors: {errs:?}"
        );
    }

    /// An `inherits` base this compilation has no local `TypeInfo` for is no longer flagged here —
    /// deliberately, not an oversight (see `validate_inherits`'s own doc comment on its `None` arm).
    /// `elwindui-codegen` cannot tell "a builtin declared entirely in `elwindui-core`" apart from a
    /// genuine typo without a shape table, so it assumes the former, the same way every other
    /// builtin-shape decision in this codebase now does. A genuine typo (`inherits DoesNotExist`)
    /// still fails to compile — just later, at `#[class]`'s own generated-code level (`cannot find
    /// macro __elwindui_inherit_DoesNotExist`) rather than here.
    #[test]
    fn accepts_inherits_of_an_unresolved_base_deferring_to_the_generated_code() {
        let src = r#"
        struct Foo {
            body: view! {
                VerticalLayout { }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("DoesNotExist"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert!(
            validate(&modules).is_ok(),
            "an unresolved `inherits` base should no longer be rejected by this pass"
        );
    }

    /// `inherits NativeControl` is a pure category tag checked for *consistency* against the
    /// structurally-inferred `is_native` (see `codegen::build_symbol_table`'s `resolve_is_native`)
    /// — claiming it while the `view` root is actually virtual is an error.
    #[test]
    fn rejects_inherits_native_control_when_view_root_is_virtual() {
        let src = r#"
        struct Foo {
            body: view! {
                VerticalLayout { }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("NativeControl"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("NativeControl")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn accepts_inherits_native_control_when_view_root_is_native() {
        let src = r#"
        struct Foo {
            body: view! {
                Window { title: "x", content: TextBlock { text: "hi" } }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("NativeControl"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// A plain `component`+`view` pair with *no* `inherits` at all is still correctly inferred as
    /// virtual when its view's root is a virtual builtin — `is_native` is structural, not merely
    /// "did the author write `inherits`" (mirrors `examples/notepad`'s real `DocumentView`).
    #[test]
    fn is_native_is_inferred_recursively_without_requiring_inherits() {
        let src = r#"
        struct DocumentViewLike {
            body: view! {
                VerticalLayout { }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let table = codegen::build_symbol_table(&modules);
        let info = table
            .resolve(&modules[0], "DocumentViewLike")
            .expect("resolves");
        assert!(!info.is_native);

        let native_info = table.resolve(&modules[0], "Window").expect("resolves");
        assert!(native_info.is_native);

        let virtual_builtin_info = table
            .resolve(&modules[0], "VerticalLayout")
            .expect("resolves");
        assert!(!virtual_builtin_info.is_native);
    }

    /// `Window` declares `#[native]` with **no** `inherits` at all (unlike `Button`/`TextArea`/...,
    /// which reach `is_native` via `inherits NativeControl` — see `Window`'s own `#[class]` doc comment
    /// for why `Window` deliberately doesn't share that tag). `resolve_is_native`'s `#[native]`
    /// fallback must still resolve it to native.
    #[test]
    fn window_is_native_via_native_attribute_without_inherits() {
        let modules = crate::test_builtin_modules();
        let window_module = modules
            .iter()
            .find(|m| {
                m.items
                    .iter()
                    .any(|i| matches!(i, Item::Component(c) if c.name == "Window"))
            })
            .expect("Window's module");
        let Item::Component(window_def) = window_module
            .items
            .iter()
            .find(|i| matches!(i, Item::Component(c) if c.name == "Window"))
            .unwrap()
        else {
            unreachable!()
        };
        assert!(
            window_def.base.is_none(),
            "Window must have no `inherits` base"
        );
        assert!(window_def.native, "Window must be #[native]");

        let table = codegen::build_symbol_table(&modules);
        let info = table.resolve(window_module, "Window").expect("resolves");
        assert!(info.is_native);
        assert!(!info.has_view);
        assert_eq!(info.content_field.as_deref(), Some("content"));
    }

    /// `#[content(field_name)]` (WinUI3's `ContentPropertyAttribute` equivalent) must name a real
    /// field of the component it's declared on — a typo here would otherwise silently mean "no bare
    /// nested child ever binds anywhere", so it's checked statically instead of only surfacing (if
    /// at all) as a `build_component_args` codegen panic the first time someone actually nests a
    /// bare child under it.
    #[test]
    fn rejects_content_attribute_naming_an_unknown_field() {
        let src = r#"
        #[content(no_such_field)]
        struct Foo {
            #[param]
            label: String,
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("#[content(no_such_field)]")),
            "errors: {errs:?}"
        );
    }

    /// `#[native]` requires a `base`-less declaration — `resolve_is_native`'s fallback only checks
    /// `#[native]` when there's no `inherits` base to begin with (`validate_inherits` is never even
    /// reached for a base-less component), so combining both is a static error instead of silently
    /// ignoring one.
    #[test]
    fn rejects_native_attribute_combined_with_inherits() {
        let component = ComponentDef {
            name: "Foo".to_string(),
            base: Some("NativeControl".to_string()),
            base_path: None,
            fields: Vec::new(),
            computed_overrides: Vec::new(),
            methods: Vec::new(),
            embedded: false,
            sealed: false,
            native: true,
            is_abstract: false,
            text_style: false,
            content_field: None,
            content_lazy: false,
        };
        let modules: Vec<_> = std::iter::once(module_with_component(component, None))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("#[native]") && e.contains("inherits")),
            "errors: {errs:?}"
        );
    }

    /// `#[native]` means "hand-written per backend crate" — a component that also writes its own
    /// `view` contradicts that (there'd be generated Rust *and* a claimed hand-written one).
    #[test]
    fn rejects_native_attribute_combined_with_own_view() {
        let component = ComponentDef {
            name: "Foo".to_string(),
            base: None,
            base_path: None,
            fields: Vec::new(),
            computed_overrides: Vec::new(),
            methods: Vec::new(),
            embedded: false,
            sealed: false,
            native: true,
            is_abstract: false,
            text_style: false,
            content_field: None,
            content_lazy: false,
        };
        let (on_mount, on_unmount, on_update, lets, root) =
            crate::parser::parse_view_body("VerticalLayout { }").expect("view body should parse");
        let view = crate::ast::ViewDef {
            target: "Foo".to_string(),
            is_template: false,
            on_mount,
            on_unmount,
            template_header: None,
            on_update,
            lets,
            root,
            implicit_owner: None,
        };
        let modules: Vec<_> = std::iter::once(module_with_component(component, Some(view)))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("#[native]") && e.contains("view")),
            "errors: {errs:?}"
        );
    }

    /// Issue #68 bug 1: a component with its own `view` but no `inherits <Base>` used to sail
    /// through `validate::validate` and only fail much later, at real `cargo build` time, with a
    /// baffling `cannot find attribute 'inherent' in this scope` from `rustc` (`codegen.rs`'s
    /// non-composed path always tags `component_property_api` `#[inherent]`, meaningful only
    /// inside an `#[elwindui::class]`-wrapped `impl`). `view!`'s top-level attributes write into
    /// the inherited base's own fields and its bare child elements bind into the base's
    /// `#[content(field_name)]` property — with no base, neither has anywhere to go — so this is
    /// now a real, early diagnostic instead.
    #[test]
    fn rejects_own_view_with_no_inherits_base() {
        let src = r#"
        struct Foo {
            body: view! {
                TextBlock { text: "hi" }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("Foo") && e.contains("inherits")),
            "errors: {errs:?}"
        );
    }

    /// A `view`-less component has no such requirement — §4's "pure data definition" components
    /// never need a base at all (only a `view!` field creates the "where does this write to"
    /// question `rejects_own_view_with_no_inherits_base` covers).
    #[test]
    fn accepts_view_less_component_with_no_inherits_base() {
        let src = r#"
        struct Foo {
            #[param]
            value: i32,
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// `#[native]`, like `#[embedded]`, only makes sense on one of this crate's own builtin shape
    /// components — a consumer's own source has no way to actually provide a hand-written
    /// per-backend implementation for it.
    #[test]
    fn rejects_native_attribute_outside_builtin_module() {
        let component = ComponentDef {
            name: "Foo".to_string(),
            base: None,
            base_path: None,
            fields: Vec::new(),
            computed_overrides: Vec::new(),
            methods: Vec::new(),
            embedded: false,
            sealed: false,
            native: true,
            is_abstract: false,
            text_style: false,
            content_field: None,
            content_lazy: false,
        };
        let modules: Vec<_> = std::iter::once(module_with_component(component, None))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("#[native]") && e.contains("BUILTIN_SHAPE_SOURCE")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn rejects_text_style_attribute_outside_builtin_module() {
        let src = r#"
        #[text_style]
        struct Foo {
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("#[text_style]") && e.contains("BUILTIN_SHAPE_SOURCE")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn rejects_text_style_attribute_combined_with_own_field_of_the_same_name() {
        // `component_frontend.rs`'s real frontend never auto-injects `TEXT_STYLE_FIELDS` into
        // `ComponentDef::fields` at all (only `testdata.rs`'s Rust-literal builtin fixtures do, the
        // same way `parser.rs`'s old text-DSL frontend used to) — this check specifically fires on
        // a *duplicate* `font_size` entry, so the fixture is built by hand to reproduce that shape
        // rather than parsed from any DSL text.
        let mut fields = crate::text_style::text_style_field_defs();
        fields.push(FieldDef {
            name: "font_size".to_string(),
            ty: "Option<f32>".to_string(),
            kind: FieldKind::Prop,
            attrs: Vec::new(),
            initializer: None,
        });
        let component = ComponentDef {
            name: "Foo".to_string(),
            base: None,
            base_path: None,
            fields,
            computed_overrides: Vec::new(),
            methods: Vec::new(),
            embedded: false,
            sealed: false,
            native: false,
            is_abstract: false,
            text_style: true,
            content_field: None,
            content_lazy: false,
        };
        let mut module = module_with_component(component, None);
        module.is_builtin = true;
        let modules: Vec<_> = std::iter::once(module)
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("#[text_style]") && e.contains("font_size")),
            "errors: {errs:?}"
        );
    }

    /// A native-backed leaf (`Window`, `has_view == false && is_native == true`) has no generated
    /// Rust to inherit from — only `NativeControl` may be used as a pure category tag. `Window`
    /// (not `Button`, unlike before `#[sealed]` existed) is used here because it isn't itself
    /// `#[sealed]` — `Button` now gets rejected for that reason first instead (see
    /// `rejects_inherits_of_a_sealed_component`), which would no longer exercise this underlying
    /// native-leaf rejection path.
    #[test]
    fn rejects_inherits_of_a_native_leaf_with_no_matching_view() {
        let src = r#"
        struct MyWindow {
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("Window"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("has no `view MyWindow`")),
            "errors: {errs:?}"
        );
    }

    /// `Window` is a hand-written native host with real fields and no `UIElement` implementation of
    /// its own ("host composition", `codegen::TypeInfo::host_composition_base`) — inheriting it is
    /// allowed exactly like inheriting a primitive shape family (`Control`/`Rectangle`): the
    /// inheritor's own `view` root must literally construct it. See `examples/notepad`'s real
    /// `NotepadWindow inherits Window`.
    #[test]
    fn accepts_inherits_of_a_native_host_with_matching_view_root() {
        let src = r#"
        struct MyWindow {
            body: view! {
                Window { title: "x", content: TextBlock { text: "hi" } }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("Window"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// `Button` is `#[sealed]` (docs/specs/dsl_spec.md 付録A) — `validate_inherits` must reject a
    /// further `inherits Button` for that reason specifically, not just the more general
    /// native-backed-leaf rejection `rejects_inherits_of_a_native_leaf` covers.
    #[test]
    fn rejects_inherits_of_a_sealed_component() {
        let src = r#"
        struct MyButton {
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("Button"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("Button") && e.contains("sealed")),
            "errors: {errs:?}"
        );
    }

    /// A logical component (`has_view == true`, e.g. `ContentControl`) may be inherited with *no*
    /// `view` of its own at all — WinUI3-style template inheritance (`codegen::resolve_view_for`).
    #[test]
    fn accepts_inheriting_a_logical_component_with_no_own_view() {
        let src = r#"
        struct LabeledPanel {
            #[param]
            label: String,
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("ContentControl"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// A logical component base's `view` is a full template override when the derived writes its
    /// own — unlike the primitive-shape-family case, there's no constraint that the root element
    /// literally construct `Base`.
    #[test]
    fn accepts_full_view_override_of_a_logical_component_base() {
        let src = r#"
        struct LabeledPanel {
            #[param]
            label: String,
            body: view! {
                VerticalLayout { TextBlock { text: label } }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("ContentControl"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// A redeclared `#[computed]` field matching an inherited one is an intentional override only
    /// when marked `#[override]` — otherwise it's an accidental-shadowing error.
    #[test]
    fn rejects_computed_field_override_without_override_attr() {
        let module = crate::test_module(&[
            (
                None,
                r#"struct Base { #[computed(expr = "base".to_string())] label: String, }"#,
                None,
            ),
            (
                Some("Base"),
                r#"struct Derived { #[computed(expr = "derived".to_string())] label: String, }"#,
                None,
            ),
        ])
        .expect("should build");
        let modules = vec![module];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("add #[overrides]")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn accepts_computed_field_override_with_override_attr() {
        // Field-level `#[overrides]` (docs/specs/dsl_spec.md §3) now parses via
        // `attr_frontend::fields_from_item_struct`, so this exercises the real
        // struct-field frontend end to end instead of hand-building the `Derived`
        // `ComponentDef`.
        let module = crate::test_module(&[
            (
                Some("VerticalLayout"),
                r#"struct Base { #[computed(expr = "base".to_string())] label: String, body: view! { }, }"#,
                None,
            ),
            (
                Some("Base"),
                r#"struct Derived { #[computed(expr = "derived".to_string())] #[overrides] label: String, body: view! { }, }"#,
                None,
            ),
        ])
        .expect("should build");
        assert_eq!(validate(&[module]), Ok(()));
    }

    /// `#[override] fn` must name-match a base `#[virtual]` method with the same signature.
    #[test]
    fn rejects_override_method_with_no_matching_virtual_base_method() {
        let module = crate::test_module(&[
            (
                None,
                r#"struct Base {}"#,
                Some(
                    r#"impl Base {
                        #[overridable]
                        fn label(&self) -> String { "base".to_string() }
                    }"#,
                ),
            ),
            (
                Some("Base"),
                r#"struct Derived {}"#,
                Some(
                    r#"impl Derived {
                        #[overrides]
                        fn not_label(&self) -> String { "derived".to_string() }
                    }"#,
                ),
            ),
        ])
        .expect("should build");
        let modules = vec![module];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("no matching #[overridable] method")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn rejects_override_method_with_mismatched_signature() {
        let module = crate::test_module(&[
            (
                None,
                r#"struct Base {}"#,
                Some(
                    r#"impl Base {
                        #[overridable]
                        fn label(&self) -> String { "base".to_string() }
                    }"#,
                ),
            ),
            (
                Some("Base"),
                r#"struct Derived {}"#,
                Some(
                    r#"impl Derived {
                        #[overrides]
                        fn label(&self, suffix: i32) -> String { format!("derived{}", suffix) }
                    }"#,
                ),
            ),
        ])
        .expect("should build");
        let modules = vec![module];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("different signature")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn accepts_override_method_with_matching_signature() {
        let module = crate::test_module(&[
            (
                Some("VerticalLayout"),
                r#"struct Base { body: view! { }, }"#,
                Some(
                    r#"impl Base {
                        #[overridable]
                        fn label(&self) -> String { "base".to_string() }
                    }"#,
                ),
            ),
            (
                Some("Base"),
                r#"struct Derived {}"#,
                Some(
                    r#"impl Derived {
                        #[overrides]
                        fn label(&self) -> String { format!("{}!", base::label()) }
                    }"#,
                ),
            ),
        ])
        .expect("should build");
        let modules = vec![module];
        assert_eq!(validate(&modules), Ok(()));
    }

    #[test]
    fn rejects_attached_field_without_default_value() {
        let src = r#"
        struct Grid {
            #[attached]
            row: i32,
        }
        "#;
        let modules = vec![component_module(None, src)];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("default value")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn rejects_unknown_attached_property() {
        let module = crate::test_module(&[
            (
                None,
                r#"struct MyGrid { #[attached(default = 0)] row: i32, }"#,
                None,
            ),
            (
                None,
                r#"
                struct Foo {
                    body: view! {
                        VerticalLayout {
                            TextBlock { text: "hi", MyGrid::column: 1 }
                        }
                    },
                }
                "#,
                None,
            ),
        ])
        .expect("should build");
        let modules = vec![module];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("no #[attached] property named `column`")),
            "errors: {errs:?}"
        );
    }

    #[test]
    fn rejects_attached_property_on_unknown_owner() {
        let src = r#"
        struct Foo {
            body: view! {
                VerticalLayout {
                    TextBlock { text: "hi", NoSuchOwner::row: 1 }
                }
            },
        }
        "#;
        let modules = vec![component_module(None, src)];
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("not a known component/builtin")),
            "errors: {errs:?}"
        );
    }

    /// An attached property may be set on an element that isn't actually nested under a matching
    /// owner anywhere — like WPF, this is inert at runtime, not a static error.
    #[test]
    fn accepts_attached_property_even_when_not_nested_under_its_owner() {
        let module = crate::test_module(&[
            (
                None,
                r#"
                struct MyGrid {
                    #[attached(default = 0)]
                    row: i32,
                    #[attached(default = 0)]
                    column: i32,
                }
                "#,
                None,
            ),
            (
                Some("VerticalLayout"),
                r#"
                struct Foo {
                    body: view! {
                        TextBlock { text: "hi", MyGrid::row: 1, MyGrid::column: 0 }
                    },
                }
                "#,
                None,
            ),
        ])
        .expect("should build");
        let modules = vec![module];
        assert_eq!(validate(&modules), Ok(()));
    }

    #[test]
    fn rejects_non_exhaustive_enum_match_in_a_view() {
        let item_enum: syn::ItemEnum =
            syn::parse_str("enum Status { Loading, Ready }").expect("enum should parse");
        let enum_def = crate::component_frontend::enum_def_from_item_enum(&item_enum)
            .expect("enum should build");
        let mut module = component_module(
            None,
            r#"
            struct Screen {
                status: Status,
                body: view! {
                    VerticalLayout {
                        match status {
                            Status::Loading => TextBlock { text: "loading" },
                        }
                    }
                },
            }
            "#,
        );
        module.items.insert(0, Item::Enum(enum_def));
        let modules = vec![module];
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("not exhaustive") && error.contains("Ready")),
            "errors: {errors:?}"
        );
    }

    #[test]
    fn rejects_shortcut_on_non_routed_attribute() {
        let src = r#"
        struct SaveField {
            body: view! {
                Button {
                    #[shortcut("Ctrl+S")]
                    text: "Save"
                }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors.iter().any(|e| e.contains("#[routed]")),
            "errors: {errors:?}"
        );
    }

    #[test]
    fn rejects_invalid_shortcut_key_spec() {
        let src = r#"
        struct SaveField {
            body: view! {
                Button {
                    #[shortcut("Hyper+S")]
                    on_click: save
                }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors.iter().any(|e| e.contains("Hyper")),
            "errors: {errors:?}"
        );
    }

    #[test]
    fn accepts_valid_shortcut_on_routed_attribute() {
        let src = r#"
        struct SaveField {
            body: view! {
                Button {
                    #[shortcut("Ctrl+S")]
                    on_click: save
                }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(Some("VerticalLayout"), src))
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    #[test]
    fn rejects_two_way_target_without_capability() {
        let src = r#"
        struct Search {
            #[state(default = String::new())]
            query: String,
            body: view! { TextBlock { text <=> query } },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("does not support #[two_way]")),
            "errors: {errors:?}"
        );
    }

    /// Builds the `viewmodel Row` + `viewmodel Rows` + `component Search inherits VerticalLayout`
    /// combination `validates_for_item_two_way_targets` exercises repeatedly, parameterized over
    /// `Rows.rows`'s item type and the two-way target expression — the same two knobs the old
    /// DSL-text version of this test turned via `str::replace` on one shared `valid_src` string.
    fn for_item_two_way_modules(row_item_type: &str, two_way_target: &str) -> Vec<Module> {
        let row_module = viewmodel_module_from_rust(
            r#"
            mod row_mod {
                struct Row {
                    #[observable(default = String::new())]
                    content: String,
                    #[computed(expr = content)]
                    label: String,
                }
            }
            "#,
        );
        let rows_module = viewmodel_module_from_rust(&format!(
            r#"
            mod rows_mod {{
                struct Rows {{
                    #[observable(default = Vec::new())]
                    rows: Vec<{row_item_type}>,
                }}
            }}
            "#
        ));
        let search_src = format!(
            r#"
            struct Search {{
                #[bindable]
                vm: Rc<Rows>,
                body: view! {{
                    for row in vm.rows {{ TextArea {{ text <=> {two_way_target} }} }}
                }},
            }}
            "#
        );
        vec![
            row_module,
            rows_module,
            component_module(Some("VerticalLayout"), &search_src),
        ]
    }

    #[test]
    fn validates_for_item_two_way_targets() {
        let expression_src = r#"
        struct Search {
            body: view! { TextArea { text <=> format!("fixed") } },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, expression_src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("two-way RHS must be")),
            "errors: {errors:?}"
        );

        let for_src = r#"
        struct Search {
            #[param]
            items: Vec<String>,
            body: view! {
                VerticalLayout {
                    for item in items { TextArea { text <=> item.content } }
                }
            },
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, for_src))
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("does not provide stable Vec<Rc<T>> item identity")),
            "errors: {errors:?}"
        );

        let modules: Vec<_> = for_item_two_way_modules("Row", "row.content")
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        validate(&modules).expect("direct observable for-item field must be writable");

        let explicit_rc_row_module = viewmodel_module_from_rust(
            r#"
            mod explicit_rc_row_mod {
                struct Row {
                    #[observable(default = String::new())]
                    content: String,
                }
            }
            "#,
        );
        let explicit_rc_search_src = r#"
        struct Search {
            #[param]
            items: Vec<Rc<Row>>,
            body: view! {
                for row in items { TextArea { text <=> row.content } }
            },
        }
        "#;
        let modules: Vec<_> = [
            explicit_rc_row_module,
            component_module(Some("VerticalLayout"), explicit_rc_search_src),
        ]
        .into_iter()
        .chain(crate::test_builtin_modules())
        .collect();
        validate(&modules).expect("explicit Vec<Rc<T>> item field must be writable");

        let modules: Vec<_> = for_item_two_way_modules("Row", "row.label")
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors.iter().any(|error| error.contains("is Computed")),
            "errors: {errors:?}"
        );

        let modules: Vec<_> = for_item_two_way_modules("Row", "row.content.value")
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("unsupported two-way `for` item path")),
            "errors: {errors:?}"
        );

        let modules: Vec<_> = for_item_two_way_modules("Row", "format!(\"{}\", row.content)")
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("must target a direct `row` field path")),
            "errors: {errors:?}"
        );

        let modules: Vec<_> = for_item_two_way_modules("Missing", "row.content")
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errors = validate(&modules).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("cannot resolve `for` item type `Missing`")),
            "errors: {errors:?}"
        );
    }

    #[test]
    fn rejects_simultaneous_context_menu_and_context_popup() {
        let window_src = r#"
        struct WindowWithBoth {
            body: view! {
                Window {
                    TextBlock {
                        text: "Right click",
                        context_menu: Menu {},
                        context_popup: VerticalLayout {},
                    }
                }
            },
        }
        "#;
        let modules: Vec<_> = [component_module(None, window_src)]
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter().any(|e| e
                .contains("cannot specify both `context_menu` and `context_popup` simultaneously")),
            "errors: {errs:?}"
        );
    }

    /// Issue #162 T5: a raw-`UIElement`-rooted `context_popup: view! { .. }` validates cleanly.
    #[test]
    fn accepts_deferred_view_context_popup_with_raw_root() {
        let window_src = r#"
        struct WindowWithDeferredPopup {
            body: view! {
                TextBlock {
                    text: "Open popup",
                    context_popup: view! {
                        VerticalLayout {
                            TextBlock { text: "Popup" }
                        }
                    },
                }
            },
        }
        "#;
        let modules: Vec<_> = [component_module(Some("Window"), window_src)]
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// Issue #162 §3.4: a bare `vm.field` reference inside a deferred `context_popup: view! { .. }`
    /// body validates against the *enclosing* Component's own `vm_fields` — accepted when valid.
    #[test]
    fn accepts_deferred_view_referencing_enclosing_vm_field() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod deferred_vm_mod {
                struct DeferredVm {
                    #[observable(default = String::new())]
                    selected_item: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct WindowWithDeferredVmRef {
            #[param]
            #[inject]
            vm: DeferredVm,
            body: view! {
                TextBlock {
                    text: "Open popup",
                    context_popup: view! {
                        TextBlock { text: vm.selected_item }
                    },
                }
            },
        }
        "#;
        let modules: Vec<_> = [
            viewmodel_module,
            component_module(Some("Window"), window_src),
        ]
        .into_iter()
        .chain(crate::test_builtin_modules())
        .collect();
        assert_eq!(validate(&modules), Ok(()));
    }

    /// Issue #162 §3.4: the same check must actually be rejected when the bare `vm.field`
    /// reference inside a deferred body is wrong — proving real recursive validation happens
    /// (not merely that the deferred body is silently skipped).
    #[test]
    fn rejects_deferred_view_referencing_unknown_vm_field() {
        let viewmodel_module = viewmodel_module_from_rust(
            r#"
            mod deferred_vm_mod2 {
                struct DeferredVm2 {
                    #[observable(default = String::new())]
                    selected_item: String,
                }
            }
            "#,
        );
        let window_src = r#"
        struct WindowWithBadDeferredVmRef {
            #[param]
            #[inject]
            vm: DeferredVm2,
            body: view! {
                Window {
                    TextBlock {
                        text: "Open popup",
                        context_popup: view! {
                            TextBlock { text: vm.no_such_field }
                        },
                    }
                }
            },
        }
        "#;
        let modules: Vec<_> = [viewmodel_module, component_module(None, window_src)]
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("vm.no_such_field") || e.contains("no field `no_such_field`")),
            "errors: {errs:?}"
        );
    }

    /// Issue #162 T3: a deferred view assigned to a non-`ViewFactory`-typed property is rejected.
    #[test]
    fn rejects_deferred_view_assigned_to_non_view_factory_field() {
        let window_src = r#"
        struct WindowWithMistargetedDeferredView {
            body: view! {
                Window {
                    TextBlock {
                        text: view! { TextBlock { text: "nope" } },
                    }
                }
            },
        }
        "#;
        let modules: Vec<_> = [component_module(None, window_src)]
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("ViewFactory") && e.contains("text")),
            "errors: {errs:?}"
        );
    }

    /// Issue #162 T4: `<=>` on a deferred view is rejected — a deferred view has no writable
    /// value to read back from.
    #[test]
    fn rejects_two_way_deferred_view_assignment() {
        let window_src = r#"
        struct WindowWithTwoWayDeferredView {
            body: view! {
                Window {
                    TextBlock {
                        context_popup <=> view! { TextBlock { text: "nope" } },
                    }
                }
            },
        }
        "#;
        let modules: Vec<_> = [component_module(None, window_src)]
            .into_iter()
            .chain(crate::test_builtin_modules())
            .collect();
        let errs = validate(&modules).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("<=>") && e.contains("context_popup")),
            "errors: {errs:?}"
        );
    }

    /// PR #169 review remediation, round 2, T-R2-1 (AD-R2-1): `#[async_computed]` misuse on a
    /// component field is decidable from the field's own declared kind alone — no sibling/registry
    /// lookup involved — so `validate_classified` must tag it `ItemLocal` structurally, not by
    /// re-running validation and diffing message text (the round-1 approach this contract forbids).
    #[test]
    fn t_r2_1_async_computed_misuse_is_classified_item_local() {
        let src = r#"
        struct TR21AsyncComputedMisuse {
            #[async_computed(expr = fetch())]
            value: i32,
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src)).collect();
        let diagnostics = validate_classified(&modules);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.dependency == ValidationDependency::ItemLocal
                    && d.message.contains("async_computed")),
            "{diagnostics:?}"
        );
    }

    /// PR #169 review remediation, round 2, T-R2-2 (AD-R2-1); **corrected round 3 (A1/AD-R3-1,
    /// T-R3-1)**: a base-less component's own `#[content(name)]` typo is decidable from `c` alone —
    /// `resolve_effective_fields` for a base-less component is exactly `c.fields.clone()`, no
    /// `modules` lookup involved — so this must be `ItemLocal`, not `RegistryDependent` (round 2's
    /// version of this test asserted the pre-round-3 bug's own behavior; this is the fix — see
    /// `codegen::content_field_knowledge`). This must fail on the reviewed round-2 head (`73562ab`).
    #[test]
    fn t_r3_1_local_content_field_typo_on_a_base_less_component_is_classified_item_local() {
        let src = r#"
        #[content(no_such_field)]
        struct TR31LocalContentTypo {
            #[param]
            label: String,
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let diagnostics = validate_classified(&modules);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.dependency == ValidationDependency::ItemLocal
                    && d.message.contains("#[content(no_such_field)]")),
            "{diagnostics:?}"
        );
    }

    /// PR #169 review remediation, round 3, T-R3-2: an existing local `#[content(name)]` field
    /// produces no diagnostic at all — the positive counterpart to T-R3-1.
    #[test]
    fn t_r3_2_existing_local_content_field_produces_no_diagnostic() {
        let src = r#"
        #[content(label)]
        struct TR32ExistingLocalContentField {
            #[param]
            label: String,
        }
        "#;
        let modules: Vec<_> = std::iter::once(component_module(None, src))
            .chain(crate::test_builtin_modules())
            .collect();
        let diagnostics = validate_classified(&modules);
        assert!(
            !diagnostics.iter().any(|d| d.message.contains("#[content(")),
            "{diagnostics:?}"
        );
    }

    /// PR #169 review remediation, round 3, T-R3-3: `#[content(name)]` naming a field absent from
    /// both the derived component's own fields *and* a same-crate user-defined base's own fields
    /// genuinely needs that base's `ComponentDef` (`codegen::find_component_and_module`, itself a
    /// `modules` lookup) to decide — this stays `RegistryDependent`, since a spurious same-crate
    /// registry-ordering miss under rust-analyzer could hide the base's `ComponentDef` even when the
    /// source is correctly ordered.
    #[test]
    fn t_r3_3_content_field_missing_from_a_same_crate_base_is_classified_registry_dependent() {
        let combined = crate::test_module(&[
            (
                None,
                r#"
                struct TR33SameCrateBase {
                    #[param]
                    unrelated_field: String,
                }
                "#,
                None,
            ),
            (
                Some("TR33SameCrateBase"),
                r#"
                #[content(missing_on_base)]
                struct TR33DerivedWithMissingContent {
                    #[param]
                    own_field: String,
                }
                "#,
                None,
            ),
        ])
        .expect("should build");
        let modules: Vec<_> = std::iter::once(combined)
            .chain(crate::test_builtin_modules())
            .collect();
        let diagnostics = validate_classified(&modules);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.dependency == ValidationDependency::RegistryDependent
                    && d.message.contains("#[content(missing_on_base)]")),
            "{diagnostics:?}"
        );
    }

    /// PR #169 review remediation, round 2, T-R2-3 (AD-R2-3): one component producing both an
    /// `ItemLocal` and a `RegistryDependent` diagnostic in the same `validate_classified` pass — both
    /// must appear, independently and correctly tagged, in the same result (proving classification
    /// happens per-diagnostic-site, not by collapsing the whole pass into one verdict). Uses the
    /// T-R3-3 same-crate-base `#[content(..)]` fixture (round 3) for the registry-dependent half,
    /// since a base-less one is now correctly `ItemLocal` (T-R3-1) and would no longer exercise a
    /// genuine mix.
    #[test]
    fn t_r2_3_mixed_item_local_and_registry_dependent_diagnostics_both_appear() {
        let combined = crate::test_module(&[
            (
                None,
                r#"
                struct TR23SameCrateBase {
                    #[param]
                    unrelated_field: String,
                }
                "#,
                None,
            ),
            (
                Some("TR23SameCrateBase"),
                r#"
                #[content(missing_on_base)]
                struct TR23Mixed {
                    #[async_computed(expr = fetch())]
                    value: i32,
                }
                "#,
                None,
            ),
        ])
        .expect("should build");
        let modules: Vec<_> = std::iter::once(combined)
            .chain(crate::test_builtin_modules())
            .collect();
        let diagnostics = validate_classified(&modules);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.dependency == ValidationDependency::ItemLocal
                    && d.message.contains("async_computed")),
            "missing item-local diagnostic: {diagnostics:?}"
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.dependency == ValidationDependency::RegistryDependent
                    && d.message.contains("#[content(missing_on_base)]")),
            "missing registry-dependent diagnostic: {diagnostics:?}"
        );
    }
}
