//! Issue #146: rust-analyzer dual expansion for `#[elwindui::component]`/`#[elwindui::theme]`.
//!
//! `component_frontend.rs`/`theme_frontend.rs`'s same-crate registries (`same_crate_components`,
//! `same_crate_environment_keys`) assume ordinary `cargo build`'s "one process per crate, expanded in
//! source order" contract — see those modules' own doc comments. rust-analyzer instead runs one
//! persistent `proc-macro-srv` per workspace and expands macros on demand, so a registry lookup that
//! is guaranteed to succeed under real `rustc` can fail spuriously there even when the source is
//! correctly ordered, producing the exact "no `#[elwindui::component] struct Name { .. }` was
//! expanded before this `impl` block" / "no `#[elwindui::environment_key]` was declared earlier in
//! this crate" ghost diagnostics Issue #146 tracks.
//!
//! `crates/elwindui-macros/src/class.rs` already solved this once, for `#[elwindui_macros::class]` —
//! this module ports the same *dual expansion* model to Component/Theme:
//!
//! ```text
//! normal rustc/cargo
//!     -> the existing strict registry-backed expansion (component_frontend.rs/theme_frontend.rs,
//!        unchanged)
//!     -> #[cfg(not(rust_analyzer))] real generated items
//!
//! rust-analyzer
//!     -> source-local/self-contained shadow expansion (this module)
//!     -> #[cfg(rust_analyzer)] shadow items
//! ```
//!
//! Two ground rules, both load-bearing (`docs/design/tools/codegen_design.md` §3.2a):
//!
//! - **Normal rustc strict semantics never change.** A genuinely missing same-crate Component
//!   struct/Environment Key stays a real `cargo build`/`cargo check` error — every shadow builder
//!   here is *additive*, gated to only ever appear under `cfg(rust_analyzer)`, and every real
//!   registry-dependent diagnostic this module's callers preserve stays gated to
//!   `cfg(not(rust_analyzer))` rather than being deleted or downgraded.
//! - **A shadow is source-local.** It never scans the filesystem, never detects rust-analyzer from
//!   inside the proc-macro process itself (`cfg(rust_analyzer)` is the *only* signal — applied to
//!   generated Rust items, never read back at macro-execution time), and never guesses at another
//!   same-crate registry entry's shape when that entry can't be found. `build_component_struct_shadow`
//!   in particular only ever consults the one `syn::ItemStruct`/`ast::ComponentDef` it was handed —
//!   see `component_frontend::component_public_shape`'s own doc comment for the exact
//!   source-local-only field classification both it and real (view-less) generation share.
//!
//! A shadow's own body is never a runtime reimplementation — every method here is `unreachable!()`.
//! It exists purely to give rust-analyzer's name/type resolution a self-contained, always-succeeding
//! surface; real behavior is exclusively what `cfg(not(rust_analyzer))` generation already produces.
//! For Control-derived targets that surface includes analysis-only
//! `TemplateProperty<KEY>`/`WritableTemplateProperty<KEY>` impls with the exact associated `Value`
//! from the shared component metadata. Those impls never construct, mount, subscribe, or run
//! lifecycle code; read-only fields receive no writable impl.

use crate::ast::{self, ComponentDef};
use crate::codegen::{
    dsl_type_ident, is_external_host_composition_base, own_type_alias, own_type_alias_ident,
};
use crate::macro_route::{
    concrete_alias, concrete_alias_ident, inheritance_macros, own_ext_bound_trait_ident,
    own_ext_policy_ident, parent_link_ident, parent_module_ident, sealed_check_ident,
};
// `ComponentPublicShape` is not named directly in this file (only `component_public_shape`'s return
// value, used structurally) but is re-exported as part of this module's own documented surface
// (`docs/design/tools/codegen_design.md` §3.2a) alongside the function/enum this file does use.
#[allow(unused_imports)]
pub(crate) use crate::component_frontend::{
    ComponentConstructorReturn, ComponentPublicShape, ShadowVisibility, TemplateCapabilityOrigin,
    TemplateCapabilityShape, component_public_shape, template_capability_shapes,
};
use proc_macro2::TokenStream;
use quote::quote;

/// Parses `tokens` as a sequence of top-level Rust items and appends `#[cfg(not(rust_analyzer))]` to
/// every one of them, in place — the real-generation half of this module's dual expansion model
/// (`docs/design/tools/codegen_design.md` §3.2a). Every `#[elwindui::component]`/`#[elwindui::theme]`
/// real generated item is routed through this exactly once, so rust-analyzer never sees both the real
/// output and this module's shadow for the same declaration at once (which would be a duplicate
/// definition, not a diagnostic improvement).
///
/// Deliberately item-level (`syn::Item`'s own `attrs` field), never module-wrapping: moving generated
/// items into a synthetic `mod { .. }` would change their effective path, breaking any other generated
/// code that names them by their current (crate-root-flat) path — see `component_frontend.rs`'s own
/// doc comment on why every `#[elwindui::component]`-generated type lives at a flat crate-root path
/// today. A macro-generated helper item, `impl`, `trait`, or `macro_rules!` item all keep their
/// original module scope; only a `#[cfg(not(rust_analyzer))]` attribute is added to each.
///
/// Fails explicitly (rather than silently returning `tokens` unchanged) if `tokens` doesn't parse as
/// a plain sequence of top-level items — that would mean a caller handed this something other than
/// what `elwindui-codegen`'s own generators produce, an internal invariant violation worth surfacing
/// loudly rather than masking.
pub(crate) fn gate_real_items_for_rustc(tokens: TokenStream) -> Result<TokenStream, String> {
    gate_top_level_items(tokens, quote! { not(rust_analyzer) }).map_err(|error| {
        format!(
            "internal: rust_analyzer_shadow::gate_real_items_for_rustc: failed to parse generated \
             tokens as a sequence of top-level items: {error}"
        )
    })
}

/// The shadow-side counterpart to `gate_real_items_for_rustc`: parses `tokens` as a sequence of
/// top-level items and appends `#[cfg(rust_analyzer)]` to each one **individually**, in place —
/// deliberately *not* a single enclosing `const _: () = { .. };` block. An earlier revision of every
/// shadow builder in this module wrapped its own struct/impl items in exactly such a block for
/// convenience; that broke rust-analyzer's own name resolution outright, because an item declared
/// inside an anonymous `const _: () = { .. };` is scoped to that block and invisible to the rest of
/// the file — under `RUSTFLAGS="--cfg rust_analyzer"` (`docs/design/tools/codegen_design.md` §3.2a's
/// own deterministic stand-in for real rust-analyzer expansion), every `Theme`/Component shadow name
/// (`DefaultTheme`, `ThemeDemoWindow`, ...) came back "not found in this scope" — exactly the
/// regression T10 exists to catch. Every item stays gated but otherwise ordinary and directly
/// name-resolvable at its original module scope, mirroring `gate_real_items_for_rustc`'s own item-level
/// (never module-wrapping) approach for the real side.
fn gate_shadow_items(tokens: TokenStream) -> Result<TokenStream, String> {
    gate_top_level_items(tokens, quote! { rust_analyzer }).map_err(|error| {
        format!(
            "internal: rust_analyzer_shadow::gate_shadow_items: failed to parse shadow tokens as a \
             sequence of top-level items: {error}"
        )
    })
}

fn gate_top_level_items(
    tokens: TokenStream,
    cfg_predicate: TokenStream,
) -> Result<TokenStream, String> {
    let file: syn::File = syn::parse2(tokens).map_err(|error| error.to_string())?;
    let mut out = TokenStream::new();
    for mut item in file.items {
        push_cfg(&mut item, &cfg_predicate);
        out.extend(quote! { #item });
    }
    Ok(out)
}

/// Appends `#[cfg(#cfg_predicate)] #[allow(unexpected_cfgs)]` to whichever top-level item variant
/// `item` is. `#[allow(unexpected_cfgs)]` mirrors every `#[cfg(rust_analyzer)]`/`#[cfg(not(rust_analyzer))]`
/// emission `class.rs` already does (its `deref_shadow`/`build_rust_analyzer_shadow` call sites) —
/// belt-and-suspenders alongside the workspace-level `check-cfg` registration (root `Cargo.toml`) for
/// any generated code that ends up compiled outside this workspace's own lint configuration.
/// `syn::Item` is `#[non_exhaustive]` and a few variants (e.g. `Verbatim`) carry no `attrs` field at
/// all — left untouched; `elwindui-codegen`'s own generators never actually produce one of those at
/// the top level.
fn push_cfg(item: &mut syn::Item, cfg_predicate: &TokenStream) {
    let cfg_attrs: [syn::Attribute; 2] = [
        syn::parse_quote!(#[cfg(#cfg_predicate)]),
        syn::parse_quote!(#[allow(unexpected_cfgs)]),
    ];
    let attrs = match item {
        syn::Item::Const(i) => &mut i.attrs,
        syn::Item::Enum(i) => &mut i.attrs,
        syn::Item::ExternCrate(i) => &mut i.attrs,
        syn::Item::Fn(i) => &mut i.attrs,
        syn::Item::ForeignMod(i) => &mut i.attrs,
        syn::Item::Impl(i) => &mut i.attrs,
        syn::Item::Macro(i) => &mut i.attrs,
        syn::Item::Mod(i) => &mut i.attrs,
        syn::Item::Static(i) => &mut i.attrs,
        syn::Item::Struct(i) => &mut i.attrs,
        syn::Item::Trait(i) => &mut i.attrs,
        syn::Item::TraitAlias(i) => &mut i.attrs,
        syn::Item::Type(i) => &mut i.attrs,
        syn::Item::Union(i) => &mut i.attrs,
        syn::Item::Use(i) => &mut i.attrs,
        _ => return,
    };
    attrs.extend(cfg_attrs);
}

fn parse_type(ty: &str) -> Result<syn::Type, String> {
    syn::parse_str(ty).map_err(|error| {
        format!("internal: rust-analyzer shadow: type `{ty}` failed to parse: {error}")
    })
}

/// Emits the analysis-only `TemplateProperty` capability for the supplied component metadata.
/// The same helper is used for the component itself and for the token macro that forwards the
/// component's own capabilities to a derived shadow. Every method is intentionally inert: this
/// surface exists only so rust-analyzer can normalize the associated `Value` type and select the
/// writable trait without pretending to implement runtime template behavior.
fn template_capability_impls(
    shapes: &[TemplateCapabilityShape],
    target: TokenStream,
) -> Result<TokenStream, String> {
    let mut out = TokenStream::new();
    for capability in shapes {
        // A valid computed override has the same capability as its ancestor. Let the inherited
        // forwarding macro provide that one impl, avoiding duplicate `(Target, KEY)` impls while
        // preserving the derived field's exact type in normal rustc generation.
        if capability.overridden {
            continue;
        }
        let ty = parse_type(&capability.value_type)?;
        let key = crate::template_property_key(&capability.name);
        out.extend(quote! {
            impl elwindui::core::ui::TemplateProperty<#key> for #target {
                type Value = #ty;

                fn __template_get(&self) -> Self::Value {
                    unreachable!()
                }

                fn __template_subscribe(
                    &self,
                    _listener: impl Fn() + 'static,
                ) -> elwindui::core::reactive::Subscription {
                    unreachable!()
                }
            }
        });
        if capability.writable {
            out.extend(quote! {
                impl elwindui::core::ui::WritableTemplateProperty<#key> for #target {
                    fn __template_set(&self, _value: Self::Value) {
                        unreachable!()
                    }
                }
            });
        }
    }
    Ok(out)
}

fn template_capability_macro_ident(name: &str) -> syn::Ident {
    format_ident!("__elwindui_template_capabilities_{name}")
}

/// The rust-analyzer-only Component struct shadow (Issue #146, `docs/design/tools/codegen_design.md`
/// §3.2a) — built entirely from `item_struct`/`component`'s own source, independent of the same-crate
/// Component registry (`component_frontend::same_crate_components`) real generation depends on, so it
/// resolves identically regardless of rust-analyzer's own macro expansion order.
///
/// `base` is `component.base.as_deref()` — the ancestor's name, when this component declares one: bare for
/// a builtin and for a component of this crate, the whole path for one of another crate.
/// Emits a `Deref<Target = <ancestor>>` for it (matching `class.rs`'s own `deref_shadow`) so
/// rust-analyzer's autoderef-based method resolution can still walk to the ancestor's own methods —
/// `codegen::immediate_base_qualified_path` is reused unchanged for a same-crate user ancestor's own
/// fully-qualified path (Refs #25); a bare builtin name resolves through the facade re-export path
/// every other builtin-referencing generated code already uses (`codegen::dsl_concrete_type_path`'s
/// own `elwindui::ui::#ident` convention).
///
/// Every method body is `unreachable!()` — this type is never actually constructed; see this module's
/// own doc comment for why. `new`'s own parameter list and every accessor's own name/type/visibility
/// come from [`component_public_shape`], shared with `codegen::generate_component`'s real (view-less)
/// generation and `codegen::generate_view`'s own real `has_view` generation. `view` is `component`'s
/// own `ViewDef` when it has one — `None` for a view-less component — and drives the same
/// required/defaulted Param and full-typed Prop classification real generation makes.
pub(crate) fn build_component_struct_shadow(
    base: Option<&str>,
    item_struct: &syn::ItemStruct,
    component: &ComponentDef,
    view: Option<&ast::ViewDef>,
) -> Result<TokenStream, String> {
    let ident = &item_struct.ident;
    let shape = component_public_shape(component, view);
    let base_field = base.map(|base_name| {
        let base_type = base_type_path(component, base_name);
        quote! { pub base: #base_type, }
    });

    let mut ctor_params = TokenStream::new();
    for (name, ty) in &shape.constructor_params {
        let field_ident = format_ident!("{name}");
        let ty = parse_type(ty)?;
        ctor_params.extend(quote! { #field_ident: #ty, });
    }

    // PR #169 review remediation, round 2 (AD-R2-7): the real constructor return type — bare
    // `Self` for a view-less Component (`codegen::generate_component`), `std::rc::Rc<Self>` for a
    // `has_view` one (`codegen::generate_view`) — is read from `shape.constructor_return`, not
    // decided independently here.
    let value_constructor = quote! {
        pub fn new(#ctor_params) -> Self {
            unreachable!()
        }

        /// What `new!` in another crate evaluates to (`constructor_macro_shadow`).
        #[doc(hidden)]
        pub fn __elwindui_constructed() -> Self {
            unreachable!()
        }
    };
    let rc_constructors = quote! {
        pub fn new(#ctor_params) -> std::rc::Rc<Self> {
            unreachable!()
        }

        #[doc(hidden)]
        pub fn __elwindui_constructed() -> std::rc::Rc<Self> {
            unreachable!()
        }

        #[doc(hidden)]
        pub fn __new_unmounted(#ctor_params) -> std::rc::Rc<Self> {
            unreachable!()
        }

        #[doc(hidden)]
        pub fn __mount(
            self: &std::rc::Rc<Self>,
            _environment: elwindui::core::environment::EnvironmentContext,
        ) {
            unreachable!()
        }
    };
    let mut methods = TokenStream::new();
    for (name, ty) in &shape.defaulted_params {
        let setter_ident = format_ident!("__set_initial_param_{name}");
        let ty = parse_type(ty)?;
        methods.extend(quote! {
            #[doc(hidden)]
            pub fn #setter_ident(&self, _value: #ty) {}
        });
    }
    for (name, ty, _) in &shape.writable_fields {
        let is_prop = component
            .fields
            .iter()
            .any(|field| field.name == *name && field.kind == ast::FieldKind::Prop);
        if !is_prop {
            continue;
        }
        let setter_ident = format_ident!("__set_initial_prop_{name}");
        let ty = parse_type(ty)?;
        methods.extend(quote! {
            #[doc(hidden)]
            pub fn #setter_ident(&self, _value: #ty) {}
        });
    }
    for (name, ty, visibility) in &shape.readable_fields {
        let field_ident = format_ident!("{name}");
        let ty = parse_type(ty)?;
        let vis_tokens = shadow_vis_tokens(*visibility);
        methods.extend(quote! {
            #vis_tokens fn #field_ident(&self) -> #ty { unreachable!() }
        });
    }
    for (name, ty, visibility) in &shape.writable_fields {
        let set_ident = format_ident!("set_{name}");
        let ty = parse_type(ty)?;
        let vis_tokens = shadow_vis_tokens(*visibility);
        methods.extend(quote! {
            #vis_tokens fn #set_ident(&self, value: #ty) { unreachable!() }
        });
    }

    // A `Window` host is not a Control and therefore does not have a template-property bridge.
    // Its `content` field is a native host slot; emitting both the host's capability and an own
    // component field with the same name would create two `TemplateProperty<KEY>` impls on the
    // same shadow target.  This mirrors `generate_view`'s structural Control-only condition.
    let is_window_host = base.is_some_and(|base_name| {
        component.base_path.is_none() && is_external_host_composition_base(base_name)
    });
    // Real generation emits the bridge only from `generate_view`, which runs for a component's
    // *effective* view (`codegen::resolve_view_for`): its own authored view (ordinary or explicit
    // template), or — when it authored none — its same-crate base's effective *ordinary* view,
    // retargeted. A typed `template_view!` is never inherited, and a component with no effective
    // view is generated by `generate_component`, which emits no bridge at all (Issue #310).
    //
    // The authored-view case is source-local. The inherited case is not, so a view-less component
    // asks its same-crate base's `@if_ordinary_view` query instead of guessing. A qualified
    // external base never reaches this case: the frontend gives such a component a synthesized
    // `view! {}` of its own, exactly as real generation sees it.
    let base_is_same_crate_component = component.base_path.as_deref().is_some_and(|path| {
        matches!(
            path.split("::").next().map(str::trim),
            Some("crate" | "self" | "super")
        )
    });
    let inherits_effective_view = view.is_none() && base_is_same_crate_component;
    // The constructor shape follows the same effective-view answer (Issue #310 addendum D4): an
    // authored view (or a synthesized one) is `Rc<Self>`; a view-less component with a same-crate
    // base asks that base; anything else is the value-returning data struct.
    let constructor_items = match (view.is_some(), inherits_effective_view) {
        (true, _) => {
            debug_assert_eq!(shape.constructor_return, ComponentConstructorReturn::RcSelf);
            quote! { impl #ident { #rc_constructors } }
        }
        (false, true) => {
            let base_name = base.expect("a same-crate base path implies a base");
            let base_type_path = component.base_path.as_deref().unwrap_or(base_name);
            let path = crate::codegen::dsl_template_capability_macro_path(base_type_path);
            quote! {
                #path!(@if_effective_view {
                    impl #ident { #rc_constructors }
                } else {
                    impl #ident { #value_constructor }
                });
            }
        }
        (false, false) => quote! { impl #ident { #value_constructor } },
    };
    let capability_shapes = if is_window_host {
        Vec::new()
    } else {
        template_capability_shapes(component, component)
    };
    let direct_capability_impls = template_capability_impls(&capability_shapes, quote! { #ident })?;
    let macro_capability_impls = template_capability_impls(&capability_shapes, quote! { $target })?;
    let capability_macro_ident = template_capability_macro_ident(&ident.to_string());
    let parent_capability_macro = base.filter(|_| !is_window_host).map(|base_name| {
        let base_type_path = component.base_path.as_deref().unwrap_or(base_name);
        crate::codegen::dsl_template_capability_macro_path(base_type_path)
    });
    let parent_capability_macro_self_ref = base.filter(|_| !is_window_host).map(|base_name| {
        let base_type_path = component.base_path.as_deref().unwrap_or(base_name);
        crate::codegen::dsl_template_capability_macro_self_ref_path(base_type_path)
    });
    let parent_capability_in_macro = parent_capability_macro_self_ref.as_ref().map(|path| {
        quote! {
            #path!(@impl $target);
        }
    });
    // `generate_view` gives a template bridge only to a target whose base declares or inherits the
    // `template_properties` class capability (Issue #310): an ordinary layout's private `#[state]`
    // type must never become a public associated `Value`. Whether `base` has it is not
    // source-local, so the class hierarchy's own `@if_capability` query decides.
    let capability_gated_impls = match parent_capability_macro.as_ref() {
        Some(path) if view.is_some() => quote! {
            #path!(@if_capability template_properties {
                #direct_capability_impls
                #path!(@impl #ident);
            });
        },
        Some(path) if inherits_effective_view => quote! {
            #path!(@if_effective_view {
                #path!(@if_capability template_properties {
                    #direct_capability_impls
                    #path!(@impl #ident);
                });
            } else {});
        },
        _ => TokenStream::new(),
    };
    let parent_if_capability_in_macro = parent_capability_macro_self_ref.as_ref().map(|path| {
        quote! {
            #path!(@if_capability template_properties { $($tokens)* });
        }
    });
    // `@if_effective_view { yes } else { no }` answers "would a view-less component deriving from
    // this one have an effective view?", mirroring `codegen::resolve_view_for` (Issue #310
    // addendum D1): any authored view — ordinary, typed template, or a synthesized `view! {}` — says
    // yes (an ordinary view is retargeted, a template parent gets a synthesized composition), and a
    // view-less component asks its same-crate base. Raw `#[class]` types answer no.
    let if_effective_view_body = match view {
        Some(_) => quote! { $($yes)* },
        None if inherits_effective_view => parent_capability_macro_self_ref
            .as_ref()
            .map(|path| quote! { #path!(@if_effective_view { $($yes)* } else { $($no)* }); })
            .unwrap_or_else(|| quote! { $($no)* }),
        None => quote! { $($no)* },
    };
    let capability_macro = quote! {
        #[doc(hidden)]
        #[macro_export]
        macro_rules! #capability_macro_ident {
            (@impl $target:ty) => {
                #macro_capability_impls
                #parent_capability_in_macro
            };
            (@if_capability template_properties { $($tokens:tt)* }) => {
                #parent_if_capability_in_macro
            };
            (@if_effective_view { $($yes:tt)* } else { $($no:tt)* }) => {
                #if_effective_view_body
            };
        }
    };

    let deref_shadow = match base {
        Some(base_name) => {
            let target = base_type_path(component, base_name);
            let generics = syn::Generics::default();
            let body = quote! { unreachable!() };
            Some(crate::macro_route::base_deref(
                ident, &generics, &target, body,
            ))
        }
        None => None,
    };

    // The real component class expansion contributes its own `{Component}Ext` trait.  The
    // component frontend deliberately gates that class expansion away from rust-analyzer, so the
    // source-local shadow has to retain the trait name and the inherited bound as well.  Keep the
    // trait intentionally small: ordinary authored methods are already exposed as inherent methods
    // by `build_component_impl_shadow`, while the actual runtime dispatch/default-method chain is
    // still exclusively owned by `#[class]` on the non-rust-analyzer path.
    let component_extension_shadow = base.map(|base_name| {
        let component_ext_ident = format_ident!("{ident}Ext");
        let component_node_ident = format_ident!(
            "into_{}_node",
            snake_case_ident(&ident.to_string())
        );
        let base_trait = base_ext_trait_path(component, base_name);
        quote! {
            pub trait #component_ext_ident: #base_trait {
                fn #component_node_ident(self: std::rc::Rc<Self>) -> std::rc::Rc<dyn #component_ext_ident>
                where
                    Self: Sized + 'static,
                {
                    self
                }
            }

            impl #component_ext_ident for #ident {}
        }
    });

    // `Window` is a virtual/core trait whose concrete backend façade has the same bare name and
    // therefore cannot be reached through the normal component-parent inherit macro.  A host
    // component still has to coerce to `Rc<dyn WindowExt>` (for example, the mascot demo keeps a
    // window trait object), so forward the trait's analysis-only dispatch accessors through the
    // embedded backend façade.  The same helper is reused by this component's exported inherit
    // macro for a future component inheriting the host component.
    let window_extension_forward = base
        .filter(|base_name| {
            component.base_path.is_none() && is_external_host_composition_base(base_name)
        })
        .map(|base_name| host_extension_forward_impl(base_name, quote! { #ident }));

    let component_inherit_macro = base.map(|base_name| {
        let component_ext_ident = format_ident!("{ident}Ext");
        let component_inherit_ident = format_ident!("__elwindui_inherit_{ident}");
        let component_macro_mod_ident = format_ident!("__elwindui_macros_of_{ident}");
        let base_forward =
            if component.base_path.is_none() && is_external_host_composition_base(base_name) {
                host_extension_forward_impl(base_name, quote! { $SubType })
            } else {
            // Through this class's own module: its base may be in a module that the caller cannot name.
            let inherit = format_ident!("__elwindui_inherit_{}", dsl_type_ident(base_name));
            let parent = parent_module_ident();
            let concrete = concrete_alias_ident();
            quote! {
                $($module)*::#parent::#inherit!(
                    [$($module)*::#parent] $SubType,
                    $($module)*::#parent::__ElwindUIOwnExt,
                    $($module)*::#parent::#concrete,
                    $($module)*::#parent::#concrete;
                );
            }
        };
        let concrete = concrete_alias(ident, &item_struct.generics);
        let of_host = component.base_path.is_none() && is_external_host_composition_base(base_name);
        let link = parent_link_ident(&ident.to_string());
        let (parent_link, parent_module): (Option<_>, Option<_>) = (!of_host)
            .then(|| {
                let path = base_macro_module_prefix(component, base_name);
                let name = parent_module_ident();
                (
                    quote! {
                        #[doc(hidden)]
                        #[allow(unused_imports)]
                        pub use #path as #link;
                    },
                    quote! { pub use super::#link as #name; },
                )
            })
            .unzip();
        let inheritance = inheritance_macros(&ident.to_string());
        let (sealed, policy) = (sealed_check_ident(&ident.to_string()), own_ext_policy_ident(&ident.to_string()));
        let bound = own_ext_bound_trait_ident(&ident.to_string());
        quote! {
            // What a `#[class]` that inherits this component uses.
            #(#inheritance)*
            #[doc(hidden)]
            pub trait #bound: #component_ext_ident {}
            impl<T: #component_ext_ident> #bound for T {}
            impl #ident {
                #[doc(hidden)]
                pub fn __class_construct(
                    _self_weak: std::rc::Weak<dyn #component_ext_ident>,
                    #ctor_params
                ) -> Self {
                    unreachable!()
                }
            }

            #[doc(hidden)]
            #[macro_export]
            macro_rules! #component_inherit_ident {
                ([$($module:tt)*] $SubType:ty, $OwnTrait:path, $OwnConcrete:path, $RootConcrete:path; $($overrides:tt)*) => {
                    impl $OwnTrait for $SubType {}
                    #base_forward
                };
            }

            #parent_link
            #[doc(hidden)]
            pub mod #component_macro_mod_ident {
                pub use #component_inherit_ident;
                pub use #sealed;
                pub use #policy;
                pub use super::#bound;
                pub use super::#component_ext_ident as __ElwindUIOwnExt;
                #parent_module
                #concrete
            }
        }
    });

    // A composed component's real `#[class]` expansion implements the immediate ancestor's
    // extension trait and recursively forwards the rest of the class hierarchy.  The real class
    // items are intentionally hidden from rust-analyzer by the component frontend, so replay that
    // existing, metadata-free forwarding protocol in the source-local shadow.  The class-generated
    // inherit macro emits only inert trait/accessor glue here; it never constructs, mounts, or
    // subscribes anything.
    let base_hierarchy_shadow = base
        .filter(|base_name| !is_external_host_composition_base(base_name))
        .map(|base_name| {
            let base_path = base_type_path(component, base_name);
            let inherit_macro = base_inherit_macro_path(component, base_name);
            let own_trait_alias = base_own_trait_alias_path(component, base_name);
            let base_module = base_macro_module_prefix(component, base_name);
            quote! {
                #inherit_macro!(
                    [#base_module] #ident,
                    #own_trait_alias,
                    #base_path,
                    #base_path;
                );
            }
        });

    let id_accessors = id_accessor_shadow(ident, view)?;

    let constructor_macro =
        constructor_macro_shadow(ident, quote! { <$target>::__elwindui_constructed() });

    gate_shadow_items(quote! {
        #constructor_macro

        pub struct #ident {
            #base_field
        }

        impl #ident {
            #methods
        }

        #constructor_items
        #deref_shadow
        #window_extension_forward
        #component_extension_shadow
        #base_hierarchy_shadow
        #component_inherit_macro
        #capability_gated_impls
        #capability_macro
        #id_accessors
    })
}

/// The `#[id("name")]` accessors `codegen::generate_view` emits for a component's `let` elements
/// (Issue #421). A template's elements get none, because real generation gives them none.
///
/// Real generation builds an unqualified element inside a block that imports `elwindui::ui::*`, so
/// a name found there is that type whatever else has the name in the module, and any other name is
/// the module's. The same block gives the accessors the same types. A component that shares such a
/// name cannot be built unqualified at all; `self::Name` names it.
fn id_accessor_shadow(
    ident: &syn::Ident,
    view: Option<&ast::ViewDef>,
) -> Result<TokenStream, String> {
    let mut unqualified = TokenStream::new();
    let mut qualified = TokenStream::new();
    for binding in view
        .filter(|view| !view.is_template)
        .iter()
        .flat_map(|view| &view.lets)
    {
        let Some(id) = &binding.id else { continue };
        let accessor = format_ident!("{id}");
        let ty = parse_type(&binding.element.type_path)?;
        let accessors = if binding.element.type_path.contains("::") {
            &mut qualified
        } else {
            &mut unqualified
        };
        accessors.extend(quote! {
            pub fn #accessor(&self) -> std::rc::Rc<#ty> { unreachable!() }
        });
    }
    let qualified = (!qualified.is_empty()).then(|| quote! { impl #ident { #qualified } });
    let unqualified = (!unqualified.is_empty()).then(|| {
        let own = own_type_alias_ident(&ident.to_string());
        let alias = own_type_alias(ident, false);
        quote! {
            #alias
            const _: () = {
                #[allow(unused_imports)]
                use elwindui::ui::*;
                impl #own { #unqualified }
            };
        }
    });
    Ok(quote! { #qualified #unqualified })
}

// PR #169 review remediation, round 4 (AD-R4-4/AD-R4-5): `pub(crate)` so `codegen.rs`'s own
// `generate_component` can reuse this exact mapping for own-field accessor visibility, rather than
// duplicating a second `ShadowVisibility -> TokenStream` mapping.
pub(crate) fn shadow_vis_tokens(visibility: ShadowVisibility) -> TokenStream {
    match visibility {
        ShadowVisibility::Public => quote! { pub },
        ShadowVisibility::Private => quote! {},
    }
}

/// `base_name`'s own fully-qualified type path for a `Deref` shadow target — reuses
/// `codegen::immediate_base_qualified_path` unchanged for a same-crate user ancestor written as a
/// qualified path (Refs #25); falls back to the facade re-export path (`elwindui::ui::#ident`) every
/// other generated reference to a bare builtin name already uses
/// (`codegen::dsl_concrete_type_path`'s own convention) otherwise.
fn base_type_path(component: &ComponentDef, base_name: &str) -> TokenStream {
    if let Some(path) = crate::codegen::immediate_base_qualified_path(component, base_name) {
        return path;
    }
    let ident = format_ident!("{base_name}");
    quote! { elwindui::ui::#ident }
}

/// `base_name`'s extension-trait path for the analysis-only component class surface.  The real
/// `#[class(inherits = Base)]` expansion derives `BaseExt` from the same concrete path; preserve
/// qualified same-crate/external paths and only replace the final segment here.
fn base_ext_trait_path(component: &ComponentDef, base_name: &str) -> TokenStream {
    // `Window` is a virtual builtin: host composition stores it from `elwindui::ui`, while its
    // extension trait is named through `elwindui::core::ui`, where Core declares it.
    if component.base_path.is_none() && base_name == "Window" {
        return quote! { elwindui::core::ui::WindowExt };
    }
    if component.base_path.is_none() && base_name == "TrayIcon" {
        return quote! { elwindui::core::ui::TrayIconExt };
    }
    if component.base_path.is_none() && base_name == "ApplicationMenu" {
        return quote! { elwindui::core::ui::ApplicationMenuExt };
    }
    let mut path: syn::Path = if let Some(path) = component.base_path.as_deref() {
        syn::parse_str(path).expect("component base path must parse as a Rust path")
    } else {
        let ident = format_ident!("{base_name}");
        syn::parse_quote! { elwindui::ui::#ident }
    };
    if let Some(last) = path.segments.last_mut() {
        last.ident = format_ident!("{}Ext", last.ident);
    }
    quote! { #path }
}

fn base_inherit_macro_path(component: &ComponentDef, base_name: &str) -> TokenStream {
    let prefix = base_macro_module_prefix(component, base_name);
    let ident = format_ident!("__elwindui_inherit_{}", dsl_type_ident(base_name));
    quote! { #prefix :: #ident }
}

fn base_own_trait_alias_path(component: &ComponentDef, base_name: &str) -> TokenStream {
    let prefix = base_macro_module_prefix(component, base_name);
    quote! { #prefix :: __ElwindUIOwnExt }
}

fn base_macro_module_prefix(component: &ComponentDef, base_name: &str) -> TokenStream {
    let mut path: syn::Path = if let Some(path) = component.base_path.as_deref() {
        syn::parse_str(path).expect("component base path must parse as a Rust path")
    } else {
        let ident = format_ident!("{base_name}");
        syn::parse_quote! { elwindui::ui::#ident }
    };
    path.segments.pop();
    path.segments.push(syn::PathSegment::from(format_ident!(
        "__elwindui_macros_of_{}",
        dsl_type_ident(base_name)
    )));
    quote! { #path }
}

fn snake_case_ident(name: &str) -> String {
    let mut out = String::new();
    for (index, ch) in name.chars().enumerate() {
        if ch.is_uppercase() && index > 0 {
            out.push('_');
        }
        out.extend(ch.to_lowercase());
    }
    out
}

/// The constructor macro as `new!` in another crate calls it: it uses every value and gives the
/// result its type.
pub fn constructor_macro_shadow(ident: &syn::Ident, constructed: TokenStream) -> TokenStream {
    let name = format_ident!("__elwindui_ctor_{ident}");
    quote! {
        #[doc(hidden)]
        #[macro_export]
        macro_rules! #name {
            (@new $target:ty, props = [$(($name:ident => $value:expr)),* $(,)?]) => {{
                $(let _ = &($value);)*
                #constructed
            }};
            (@environment $target:ty) => { () };
            (@if_text_input $name:ident, { $($text:tt)* }, { $($other:tt)* }) => { $($other)* };
            (@new_initial_params $value:expr, props = [$($props:tt)*], environment = $environment:expr) => {
                let _ = $environment;
            };
            ($($other:tt)*) => {};
        }
    }
}

fn host_extension_forward_impl(base_name: &str, target: TokenStream) -> TokenStream {
    if base_name == "Window" {
        window_extension_forward_impl(target)
    } else {
        simple_host_extension_forward_impl(base_name, target)
    }
}

/// `TrayIcon` and `ApplicationMenu` have the same overridable methods.
fn simple_host_extension_forward_impl(base_name: &str, target: TokenStream) -> TokenStream {
    let base = format_ident!("{base_name}");
    let ext = format_ident!("{base_name}Ext");
    let dyn_base = format_ident!("__dyn_{}", snake_case_ident(base_name));
    quote! {
        impl elwindui::core::ui::#ext for #target {
            fn as_ui_element(&self) -> &elwindui::core::ui::#base {
                elwindui::core::ui::#ext::as_ui_element(&self.base)
            }

            fn #dyn_base(&self) -> &dyn elwindui::core::ui::#ext {
                elwindui::core::ui::#ext::#dyn_base(&self.base)
            }

            fn __dyn_x_for_show(&self) -> &dyn elwindui::core::ui::#ext {
                elwindui::core::ui::#ext::__dyn_x_for_show(&self.base)
            }

            fn __dyn_x_for_hide(&self) -> &dyn elwindui::core::ui::#ext {
                elwindui::core::ui::#ext::__dyn_x_for_hide(&self.base)
            }

            fn __dyn_x_for_close(&self) -> &dyn elwindui::core::ui::#ext {
                elwindui::core::ui::#ext::__dyn_x_for_close(&self.base)
            }

            fn __dyn_x_for_mount_override(
                &self,
            ) -> &dyn elwindui::core::ui::#ext {
                elwindui::core::ui::#ext::__dyn_x_for_mount_override(&self.base)
            }

            fn __dyn_x_for_unmount_override(
                &self,
            ) -> &dyn elwindui::core::ui::#ext {
                elwindui::core::ui::#ext::__dyn_x_for_unmount_override(&self.base)
            }
        }
    }
}

fn window_extension_forward_impl(target: TokenStream) -> TokenStream {
    quote! {
        impl elwindui::core::ui::WindowExt for #target {
            // Core `Window` is a concrete root class (Issue #313), so its root accessor is a
            // required trait item, forwarded to the embedded base like the real expansion does.
            fn as_ui_element(&self) -> &elwindui::core::ui::Window {
                elwindui::core::ui::WindowExt::as_ui_element(&self.base)
            }

            fn __dyn_window(&self) -> &dyn elwindui::core::ui::WindowExt {
                elwindui::core::ui::WindowExt::__dyn_window(&self.base)
            }

            fn __dyn_x_for_show(&self) -> &dyn elwindui::core::ui::WindowExt {
                elwindui::core::ui::WindowExt::__dyn_x_for_show(&self.base)
            }

            fn __dyn_x_for_hide(&self) -> &dyn elwindui::core::ui::WindowExt {
                elwindui::core::ui::WindowExt::__dyn_x_for_hide(&self.base)
            }

            fn __dyn_x_for_close(&self) -> &dyn elwindui::core::ui::WindowExt {
                elwindui::core::ui::WindowExt::__dyn_x_for_close(&self.base)
            }

            fn __dyn_x_for_mount_override(
                &self,
            ) -> &dyn elwindui::core::ui::WindowExt {
                elwindui::core::ui::WindowExt::__dyn_x_for_mount_override(&self.base)
            }

            fn __dyn_x_for_unmount_override(
                &self,
            ) -> &dyn elwindui::core::ui::WindowExt {
                elwindui::core::ui::WindowExt::__dyn_x_for_unmount_override(&self.base)
            }
        }
    }
}

/// The rust-analyzer-only Component impl shadow (Issue #146) — a plain inherent `impl Name { .. }`
/// exposing every `#[overridable]`/`#[overrides]` method in `item_impl` as a `pub fn`, regardless of
/// whether this component's paired `struct Name { .. }` has been expanded yet in this rust-analyzer
/// session (`component_frontend::registered_component_parts`'s own same-crate registry dependency,
/// which `lib.rs::generate_component_from_item_impl` never lets gate this shadow's own generation —
/// see that function's own doc comment).
///
/// Self-contained: reparses `item_impl` via `component_frontend::methods_from_item_impl` itself,
/// exactly like `class.rs`'s own `build_rust_analyzer_shadow` reclassifies its `impl`'s own
/// `item.items`. An item-local error here (a malformed method signature, an untagged `fn`, ...) is a
/// genuine mistake real generation would also reject — propagated as `Err`, not swallowed, so it still
/// surfaces as an ordinary (unconditional) diagnostic under rust-analyzer.
///
/// An `#[overrides]` method is included alongside `#[overridable]` ones, unconditionally `pub` here —
/// mirroring `class.rs`'s own `build_rust_analyzer_shadow` doc comment: a class's own override is
/// exactly the method body that wins at this class's own concrete type, matching real dispatch's own
/// "closest override" semantics, and the real build routes both through a `pub` surface (the
/// generated type's own inherent methods) regardless of which tag declared them.
pub(crate) fn build_component_impl_shadow(
    item_impl: &syn::ItemImpl,
) -> Result<TokenStream, String> {
    let (name, methods) = crate::component_frontend::methods_from_item_impl(item_impl)?;
    let ident = format_ident!("{name}");
    let mut out = TokenStream::new();
    for m in &methods {
        let method_ident = format_ident!("{}", m.name);
        let mut params = TokenStream::new();
        for (param_name, ty) in &m.params {
            let param_ident = format_ident!("{param_name}");
            params.extend(quote! { #param_ident: #ty, });
        }
        let ret = match &m.return_ty {
            Some(ty) => quote! { -> #ty },
            None => quote! {},
        };
        out.extend(quote! {
            pub fn #method_ident(&self, #params) #ret { unreachable!() }
        });
    }
    gate_shadow_items(quote! {
        impl #ident {
            #out
        }
    })
}

/// The rust-analyzer-only Theme shadow (Issue #146) — a no-op marker type implementing
/// `elwindui::core::theme::Theme`, entirely independent of the same-crate Environment Key registry
/// real `#[elwindui::theme]` generation resolves each field's `#[theme(value = ..)]` writable key
/// against (`component_frontend::lookup_writable_environment_key`). rust-analyzer's own role here is
/// only to resolve the marker type and confirm it implements `Theme` (for `.apply(..)` completion) —
/// it never needs a per-Environment-Key `set::<K>()` body, so this never reproduces
/// `theme_frontend::generate_theme_from_item_struct`'s own field loop at all.
///
/// `item_struct`'s own field attributes (`#[theme(value = ..)]` syntax, duplicate field names, ...)
/// are never re-validated here — a malformed one is an item-local error `theme_frontend.rs` itself
/// already rejects before this is ever reached (see its own dual-expansion split), so by the time this
/// runs, only the still-registry-dependent step (writable-key resolution) can be outstanding.
pub(crate) fn build_theme_shadow(item_struct: &syn::ItemStruct) -> Result<TokenStream, String> {
    let vis = &item_struct.vis;
    let ident = &item_struct.ident;
    gate_shadow_items(quote! {
        #vis struct #ident;

        impl elwindui::core::theme::Theme for #ident {
            fn apply(&self, _environment: &elwindui::core::environment::EnvironmentContext) {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{self, FieldDef, FieldKind, Initializer};

    fn parses_as_items(tokens: &TokenStream) {
        syn::parse2::<syn::File>(tokens.clone()).unwrap_or_else(|e| {
            panic!("shadow output is not valid Rust items: {e}\n---\n{tokens}")
        });
    }

    /// T1: every top-level item variant this crate's own generators can produce gets
    /// `#[cfg(not(rust_analyzer))]`, item names/scope stay unchanged, and the output re-parses as a
    /// `syn::File`.
    #[test]
    fn gate_real_items_for_rustc_gates_every_top_level_item_kind() {
        let input = quote! {
            pub struct DemoStruct { pub field: i32 }
            pub enum DemoEnum { A, B }
            pub trait DemoTrait { fn method(&self); }
            impl DemoTrait for DemoStruct { fn method(&self) {} }
            macro_rules! demo_macro { () => {}; }
            pub fn demo_fn() {}
        };
        let gated = gate_real_items_for_rustc(input).expect("should gate successfully");
        parses_as_items(&gated);
        let s = gated.to_string();
        assert!(s.contains("struct DemoStruct"), "{s}");
        assert!(s.contains("enum DemoEnum"), "{s}");
        assert!(s.contains("trait DemoTrait"), "{s}");
        assert!(s.contains("impl DemoTrait for DemoStruct"), "{s}");
        assert!(s.contains("macro_rules ! demo_macro"), "{s}");
        assert!(s.contains("fn demo_fn"), "{s}");
        let gate_count = s.matches("cfg (not (rust_analyzer))").count();
        assert_eq!(
            gate_count, 6,
            "every one of the 6 top-level items should be gated exactly once: {s}"
        );
    }

    #[test]
    fn gate_real_items_for_rustc_rejects_unparseable_input() {
        let input = quote! { this is not valid rust syntax at all &&& };
        let err =
            gate_real_items_for_rustc(input).expect_err("malformed input must fail explicitly");
        assert!(err.contains("internal"), "error: {err}");
    }

    /// A minimal, otherwise-empty `ViewDef` — used only to give `component_public_shape` a
    /// `Some(view)` to consult (real `has_view` components always have one), without needing a
    /// real element tree for tests that don't exercise the referenced-vs-unreferenced own
    /// `Option<T>` distinction.
    fn empty_view(target: &str) -> ast::ViewDef {
        ast::ViewDef {
            target: target.to_string(),
            is_template: false,
            on_mount: None,
            on_unmount: None,
            template_header: None,
            on_update: None,
            lets: Vec::new(),
            root: ast::ViewBody {
                attributes: Vec::new(),
                attached: Vec::new(),
                attribute_shortcuts: Vec::new(),
                children: Vec::new(),
            },
            implicit_owner: None,
        }
    }

    fn demo_component(base: Option<&str>) -> ComponentDef {
        ComponentDef {
            name: "ShadowDemo".to_string(),
            base: base.map(str::to_string),
            base_path: None,
            fields: vec![
                FieldDef {
                    name: "vm".to_string(),
                    ty: "std::rc::Rc<ShadowDemoViewModel>".to_string(),
                    kind: FieldKind::Param,
                    attrs: vec![ast::Attr::Bindable, ast::Attr::Inject],
                    initializer: None,
                },
                FieldDef {
                    name: "layout_spacing".to_string(),
                    ty: "f32".to_string(),
                    kind: FieldKind::Environment,
                    attrs: vec![ast::Attr::Environment("layout_spacing".to_string(), None)],
                    initializer: None,
                },
            ],
            computed_overrides: Vec::new(),
            methods: Vec::new(),
            embedded: false,
            sealed: false,
            native: false,
            is_abstract: false,
            text_style: false,
            content_field: None,
            content_lazy: false,
        }
    }

    /// T2: the struct shadow exposes a `new(vm)` constructor and a `layout_spacing()` getter, with a
    /// `Deref<Target = elwindui::ui::Window>` for the bare builtin ancestor — no real mount/render
    /// implementation.
    #[test]
    fn struct_shadow_exposes_constructor_and_field_accessors() {
        let component = demo_component(Some("Window"));
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[bindable]
                vm: std::rc::Rc<ShadowDemoViewModel>,
                #[environment(layout_spacing)]
                layout_spacing: f32,
            }
        };
        let view = empty_view("ShadowDemo");
        let shadow =
            build_component_struct_shadow(Some("Window"), &item_struct, &component, Some(&view))
                .expect("struct shadow should build");
        parses_as_items(&shadow);
        let s = shadow.to_string();
        assert!(s.contains("cfg (rust_analyzer)"), "{s}");
        assert!(s.contains("struct ShadowDemo"), "{s}");
        assert!(
            s.contains("fn new (vm : std :: rc :: Rc < ShadowDemoViewModel > ,)"),
            "{s}"
        );
        assert!(s.contains("std :: rc :: Rc < Self >"), "{s}");
        assert!(s.contains("fn layout_spacing (& self) -> f32"), "{s}");
        assert!(s.contains("std :: ops :: Deref for ShadowDemo"), "{s}");
        assert!(s.contains("elwindui :: ui :: Window"), "{s}");
        assert!(
            !s.contains("__view_owner"),
            "shadow must not fake runtime state: {s}"
        );
    }

    /// Issue #421: the struct shadow has the accessors real generation emits for `#[id]` elements,
    /// and nothing more for a view without one or for a template.
    #[test]
    fn struct_shadow_exposes_id_accessors() {
        let ident = format_ident!("ShadowDemo");
        let named = |id: Option<&str>, name: &str, type_path: &str| ast::LetBinding {
            id: id.map(str::to_string),
            name: name.to_string(),
            element: ast::ElementNode {
                type_path: type_path.to_string(),
                modifiers: Vec::new(),
                attributes: Vec::new(),
                attached: Vec::new(),
                attribute_shortcuts: Vec::new(),
                children: Vec::new(),
            },
        };
        let mut view = empty_view("ShadowDemo");
        view.lets = vec![named(None, "plain", "TextBlock")];
        assert!(id_accessor_shadow(&ident, Some(&view)).unwrap().is_empty());
        assert!(id_accessor_shadow(&ident, None).unwrap().is_empty());

        view.lets.push(named(Some("title"), "text", "TextBlock"));
        view.lets.push(named(Some("card"), "other", "cards::Card"));
        let shadow = id_accessor_shadow(&ident, Some(&view)).unwrap();
        parses_as_items(&shadow);
        let s = shadow.to_string();
        assert!(
            s.contains("pub fn title (& self) -> std :: rc :: Rc < TextBlock >"),
            "{s}"
        );
        assert!(
            s.contains("pub fn card (& self) -> std :: rc :: Rc < cards :: Card >"),
            "{s}"
        );
        assert!(!s.contains("fn plain"), "{s}");

        view.is_template = true;
        assert!(id_accessor_shadow(&ident, Some(&view)).unwrap().is_empty());
    }

    #[test]
    fn struct_shadow_supports_tray_icon_host_composition() {
        let component = demo_component(Some("TrayIcon"));
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[bindable]
                vm: std::rc::Rc<ShadowDemoViewModel>,
                #[environment(layout_spacing)]
                layout_spacing: f32,
            }
        };
        let view = empty_view("ShadowDemo");
        let shadow =
            build_component_struct_shadow(Some("TrayIcon"), &item_struct, &component, Some(&view))
                .expect("tray struct shadow should build");
        parses_as_items(&shadow);
        let s = shadow.to_string();
        assert!(s.contains("std :: ops :: Deref for ShadowDemo"), "{s}");
        assert!(s.contains("elwindui :: ui :: TrayIcon"), "{s}");
        assert!(
            s.contains("impl elwindui :: core :: ui :: TrayIconExt for ShadowDemo"),
            "{s}"
        );
        assert!(s.contains("__dyn_tray_icon"), "{s}");
    }

    #[test]
    fn struct_shadow_supports_application_menu_host_composition() {
        let component = demo_component(Some("ApplicationMenu"));
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[bindable]
                vm: std::rc::Rc<ShadowDemoViewModel>,
            }
        };
        let view = empty_view("ShadowDemo");
        let shadow = build_component_struct_shadow(
            Some("ApplicationMenu"),
            &item_struct,
            &component,
            Some(&view),
        )
        .expect("application menu struct shadow should build");
        parses_as_items(&shadow);
        let s = shadow.to_string();
        assert!(
            s.contains("impl elwindui :: core :: ui :: ApplicationMenuExt for ShadowDemo"),
            "{s}"
        );
        assert!(s.contains("__dyn_application_menu"), "{s}");
        assert!(!s.contains("TrayIcon"), "{s}");
    }

    #[test]
    fn struct_shadow_omits_deref_when_component_has_no_base() {
        let component = demo_component(None);
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[bindable]
                vm: std::rc::Rc<ShadowDemoViewModel>,
                #[environment(layout_spacing)]
                layout_spacing: f32,
            }
        };
        let shadow = build_component_struct_shadow(None, &item_struct, &component, None)
            .expect("struct shadow should build");
        let s = shadow.to_string();
        assert!(!s.contains("Deref"), "{s}");
    }

    /// PR #169 review remediation, round 2, T-R2-9/T-R2-10 (AD-R2-4/AD-R2-7): the shadow's own
    /// `new(..)` return type must match the real generator that would actually build this
    /// Component — bare `Self` for a view-less Component (`codegen::generate_component`),
    /// `std::rc::Rc<Self>` for a `has_view` one (`codegen::generate_view`) — read from
    /// `ComponentPublicShape::constructor_return`, not decided independently by the shadow itself.
    #[test]
    fn struct_shadow_constructor_return_matches_view_less_vs_has_view_real_generator() {
        let component = demo_component(None);
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[bindable]
                vm: std::rc::Rc<ShadowDemoViewModel>,
                #[environment(layout_spacing)]
                layout_spacing: f32,
            }
        };

        let view_less_shadow = build_component_struct_shadow(None, &item_struct, &component, None)
            .expect("struct shadow should build")
            .to_string();
        assert!(
            view_less_shadow
                .contains("pub fn new (vm : std :: rc :: Rc < ShadowDemoViewModel > ,) -> Self"),
            "a view-less Component's shadow constructor must return bare Self, matching \
             codegen::generate_component: {view_less_shadow}"
        );
        assert!(
            !view_less_shadow.contains("Rc < Self >"),
            "{view_less_shadow}"
        );

        let view = empty_view("ShadowDemo");
        let has_view_shadow =
            build_component_struct_shadow(None, &item_struct, &component, Some(&view))
                .expect("struct shadow should build")
                .to_string();
        assert!(
            has_view_shadow.contains(
                "pub fn new (vm : std :: rc :: Rc < ShadowDemoViewModel > ,) -> std :: rc :: Rc < Self >"
            ),
            "a has-view Component's shadow constructor must return Rc<Self>, matching \
             codegen::generate_view: {has_view_shadow}"
        );
    }

    /// T2: a required `Option<T>` Param remains a named constructor input and has no public setter;
    /// an ordinary Prop keeps its full `Option<T>` setter surface.
    #[test]
    fn struct_shadow_handles_required_option_param_and_state_and_prop_fields() {
        let mut component = demo_component(None);
        component.fields.push(FieldDef {
            name: "padding".to_string(),
            ty: "Option<f32>".to_string(),
            kind: FieldKind::Param,
            attrs: Vec::new(),
            initializer: None,
        });
        component.fields.push(FieldDef {
            name: "active".to_string(),
            ty: "bool".to_string(),
            kind: FieldKind::State,
            attrs: Vec::new(),
            initializer: Some(Initializer::Expr(syn::parse_quote!(false))),
        });
        component.fields.push(FieldDef {
            name: "label".to_string(),
            ty: "String".to_string(),
            kind: FieldKind::Prop,
            attrs: Vec::new(),
            initializer: Some(Initializer::Expr(syn::parse_quote!(String::new()))),
        });
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[bindable]
                vm: std::rc::Rc<ShadowDemoViewModel>,
                #[environment(layout_spacing)]
                layout_spacing: f32,
                #[param]
                padding: Option<f32>,
                #[state]
                active: bool,
                #[prop]
                label: String,
            }
        };
        let shadow = build_component_struct_shadow(None, &item_struct, &component, None)
            .expect("struct shadow should build");
        parses_as_items(&shadow);
        let s = shadow.to_string();
        // Required Param: constructor input, getter returns the declared Option<f32>, no public
        // runtime setter.
        assert!(
            s.contains("pub fn new (vm : std :: rc :: Rc < ShadowDemoViewModel > , padding : Option < f32 > ,) -> Self"),
            "padding must be a ctor param: {s}"
        );
        assert!(
            s.contains("pub fn padding (& self) -> Option < f32 >"),
            "{s}"
        );
        assert!(
            !s.contains("set_padding"),
            "required Params have no public setter: {s}"
        );
        // State: private getter/setter (no `pub`).
        assert!(s.contains("fn active (& self) -> bool"), "{s}");
        assert!(s.contains("fn set_active (& self , value : bool)"), "{s}");
        assert!(!s.contains("pub fn active"), "{s}");
        assert!(!s.contains("pub fn set_active"), "{s}");
        // Prop: public getter/setter.
        assert!(s.contains("pub fn label (& self) -> String"), "{s}");
        assert!(
            s.contains("pub fn set_label (& self , value : String)"),
            "{s}"
        );
    }

    /// RA1/RA2/RA3/RA4: the analysis-only template capability surface uses the same exact value
    /// type and writable classification as the real bridge, while an effective inherited Prop is
    /// forwarded as writable and a computed field remains read-only.
    #[test]
    fn template_capability_shapes_drive_shadow_value_and_writable_surface() {
        let mut source = demo_component(None);
        source.fields.push(FieldDef {
            name: "label".to_string(),
            ty: "String".to_string(),
            kind: FieldKind::Prop,
            attrs: Vec::new(),
            initializer: Some(Initializer::Expr(syn::parse_quote!(String::new()))),
        });
        source.fields.push(FieldDef {
            name: "read_only".to_string(),
            ty: "String".to_string(),
            kind: FieldKind::Computed,
            attrs: Vec::new(),
            initializer: Some(Initializer::Expr(syn::parse_quote!(String::new()))),
        });
        let mut effective = source.clone();
        effective.fields.insert(
            0,
            FieldDef {
                name: "base_value".to_string(),
                ty: "String".to_string(),
                kind: FieldKind::Prop,
                attrs: Vec::new(),
                initializer: Some(Initializer::Expr(syn::parse_quote!(String::new()))),
            },
        );

        let capabilities = template_capability_shapes(&source, &effective);
        let inherited = capabilities
            .iter()
            .find(|capability| capability.name == "base_value")
            .expect("inherited capability should be present");
        assert_eq!(inherited.origin, TemplateCapabilityOrigin::Inherited);
        assert!(inherited.writable);
        let read_only = capabilities
            .iter()
            .find(|capability| capability.name == "read_only")
            .expect("computed capability should be present");
        assert_eq!(read_only.origin, TemplateCapabilityOrigin::Own);
        assert_eq!(read_only.value_type, "String");
        assert!(!read_only.writable);

        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[prop]
                label: String,
                #[computed(expr = String::new())]
                read_only: String,
            }
        };
        let shadow = build_component_struct_shadow(None, &item_struct, &source, None)
            .expect("struct shadow should build")
            .to_string();
        let label_key = crate::template_property_key("label");
        let read_only_key = crate::template_property_key("read_only");
        assert!(
            shadow.contains(&format!("TemplateProperty < {label_key}u64")),
            "label capability must be emitted: {shadow}"
        );
        assert!(
            shadow.contains("type Value = String"),
            "capability associated type must preserve the declared type: {shadow}"
        );
        assert!(
            shadow.contains(&format!("WritableTemplateProperty < {label_key}u64")),
            "writable Prop capability must be emitted: {shadow}"
        );
        assert!(
            !shadow.contains(&format!("WritableTemplateProperty < {read_only_key}u64")),
            "computed capability must stay read-only: {shadow}"
        );
        parses_as_items(&shadow.parse().expect("shadow string should tokenize"));
    }

    /// A shadow's capability impls exist only inside its base's `@if_capability template_properties` gate, so an ordinary
    /// layout's private `#[state]` type cannot reach a public associated `Value`, while the
    /// component's own capability macro still forwards the question to its base.
    #[test]
    fn struct_shadow_gates_capabilities_on_the_declared_capability() {
        let mut component = demo_component(Some("HorizontalLayout"));
        component.fields.push(FieldDef {
            name: "cache".to_string(),
            ty: "PrivateCache".to_string(),
            kind: FieldKind::State,
            attrs: Vec::new(),
            initializer: Some(Initializer::Expr(syn::parse_quote!(PrivateCache::new()))),
        });
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub(crate) struct ShadowDemo {
                #[state(default = PrivateCache::new())]
                cache: PrivateCache,
            }
        };
        let view = empty_view("ShadowDemo");
        let shadow = build_component_struct_shadow(
            Some("HorizontalLayout"),
            &item_struct,
            &component,
            Some(&view),
        )
        .expect("struct shadow should build")
        .to_string();
        let gate = "__elwindui_template_capabilities_HorizontalLayout ! (@ if_capability template_properties {";
        let gate_start = shadow.find(gate).expect("capabilities must be gated");
        let macro_start = shadow
            .find("macro_rules ! __elwindui_template_capabilities_ShadowDemo")
            .expect("capability macro must be exported");
        let key = crate::template_property_key("cache");
        let direct_impl = format!("TemplateProperty < {key}u64 > for ShadowDemo");
        let direct_start = shadow.find(&direct_impl).expect("own capability is kept");
        assert!(
            gate_start < direct_start && direct_start < macro_start,
            "{shadow}"
        );
        assert!(
            shadow[macro_start..]
                .contains("(@ if_capability template_properties { $ ($ tokens) * })"),
            "the capability macro must forward the family question: {shadow}"
        );
        parses_as_items(&shadow.parse().expect("shadow string should tokenize"));
    }

    /// A view-less component is generated by `codegen::generate_component`, which emits no
    /// template-property bridge; its shadow must not invent own or inherited impls, while its own
    /// capability macro still forwards both questions to the base (Issue #310).
    #[test]
    fn view_less_struct_shadow_has_no_bridge_but_forwards_the_capability_query() {
        let component = demo_component(Some("Control"));
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[prop(default = 0)]
                depth: i32,
            }
        };
        let shadow = build_component_struct_shadow(Some("Control"), &item_struct, &component, None)
            .expect("struct shadow should build")
            .to_string();
        assert!(
            !shadow.contains("u64 > for ShadowDemo"),
            "no direct TemplateProperty impl may target a view-less shadow: {shadow}"
        );
        assert!(
            !shadow.contains("(@ impl ShadowDemo)"),
            "no inherited impls may be requested for a view-less shadow: {shadow}"
        );
        assert!(
            shadow.contains(
                "__elwindui_template_capabilities_Control ! (@ if_capability template_properties { $ ($ tokens) * })"
            ),
            "the capability macro must still forward the query: {shadow}"
        );
        parses_as_items(&shadow.parse().expect("shadow string should tokenize"));
    }

    /// Issue #310 (addendum D1/D4): a component that authors no view but derives from a same-crate
    /// component has an effective view exactly when its base has one (an inherited ordinary view,
    /// or a synthesized composition over a template parent). Its shadow asks the base's
    /// `@if_effective_view` for both the bridge and the constructor shape.
    #[test]
    fn inherited_view_shadow_asks_the_base_for_an_effective_view() {
        let mut component = demo_component(Some("OrdinaryBase"));
        component.base_path = Some("crate::OrdinaryBase".to_string());
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[prop(default = 0)]
                depth: i32,
            }
        };
        let shadow =
            build_component_struct_shadow(Some("OrdinaryBase"), &item_struct, &component, None)
                .expect("struct shadow should build")
                .to_string();
        assert!(
            shadow.contains(
                "crate :: __elwindui_template_capabilities_OrdinaryBase ! (@ if_effective_view { crate :: __elwindui_template_capabilities_OrdinaryBase ! (@ if_capability template_properties {"
            ),
            "the bridge must be gated on the base's effective view and capability: {shadow}"
        );
        assert!(
            shadow.contains(
                "(@ if_effective_view { $ ($ yes : tt) * } else { $ ($ no : tt) * }) => { $ crate :: __elwindui_template_capabilities_OrdinaryBase ! (@ if_effective_view { $ ($ yes) * } else { $ ($ no) * }) ; }"
            ),
            "a view-less component forwards the effective-view question: {shadow}"
        );
        let constructors = shadow
            .split("crate :: __elwindui_template_capabilities_OrdinaryBase ! (@ if_effective_view { impl ShadowDemo {")
            .nth(1)
            .expect("the constructor shape must be chosen by the base's effective-view answer");
        let (yes, no) = constructors
            .split_once("} else { impl ShadowDemo {")
            .expect("both constructor shapes are present");
        assert!(
            yes.contains("-> std :: rc :: Rc < Self >") && yes.contains("__new_unmounted"),
            "the effective-view branch has the Control constructors: {yes}"
        );
        assert!(
            no.split("}) ;").next().unwrap().contains("-> Self")
                && !no.split("}) ;").next().unwrap().contains("__new_unmounted"),
            "the view-less branch keeps the data-struct constructor: {no}"
        );
        parses_as_items(&shadow.parse().expect("shadow string should tokenize"));
    }

    /// An authored view of either kind answers `yes`: a typed template parent's view-less
    /// descendant is generated as a composed Control (Issue #310 addendum D1).
    #[test]
    fn template_view_shadow_answers_yes_to_the_effective_view_query() {
        let component = demo_component(Some("Control"));
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[prop(default = 0)]
                depth: i32,
            }
        };
        let view = ast::ViewDef {
            target: "ShadowDemo".to_string(),
            is_template: true,
            on_mount: None,
            on_unmount: None,
            template_header: None,
            on_update: None,
            lets: Vec::new(),
            root: ast::ViewBody {
                attributes: Vec::new(),
                attached: Vec::new(),
                attribute_shortcuts: Vec::new(),
                children: Vec::new(),
            },
            implicit_owner: None,
        };
        let shadow =
            build_component_struct_shadow(Some("Control"), &item_struct, &component, Some(&view))
                .expect("struct shadow should build")
                .to_string();
        assert!(
            shadow.contains(
                "(@ if_effective_view { $ ($ yes : tt) * } else { $ ($ no : tt) * }) => { $ ($ yes) * }"
            ),
            "a template view answers yes: {shadow}"
        );
        parses_as_items(&shadow.parse().expect("shadow string should tokenize"));
    }

    /// A component without a base is never in the Control family, so it has no capability impls.
    #[test]
    fn struct_shadow_without_base_emits_no_direct_capabilities() {
        let mut component = demo_component(None);
        component.fields.push(FieldDef {
            name: "label".to_string(),
            ty: "String".to_string(),
            kind: FieldKind::Prop,
            attrs: Vec::new(),
            initializer: Some(Initializer::Expr(syn::parse_quote!(String::new()))),
        });
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            pub struct ShadowDemo {
                #[prop]
                label: String,
            }
        };
        let shadow = build_component_struct_shadow(None, &item_struct, &component, None)
            .expect("struct shadow should build")
            .to_string();
        let key = crate::template_property_key("label");
        assert!(
            !shadow.contains(&format!("TemplateProperty < {key}u64 > for ShadowDemo")),
            "{shadow}"
        );
    }

    /// T3: the impl shadow builds from `item_impl` alone, independent of the struct registry.
    #[test]
    fn impl_shadow_exposes_overridable_and_overrides_methods() {
        let item_impl: syn::ItemImpl = syn::parse_quote! {
            impl ShadowDemoUnregistered {
                #[overridable]
                fn label(&self) -> String { "base".to_string() }

                #[overrides]
                fn on_something(&self, index: usize) {}
            }
        };
        let shadow = build_component_impl_shadow(&item_impl).expect("impl shadow should build");
        parses_as_items(&shadow);
        let s = shadow.to_string();
        assert!(s.contains("cfg (rust_analyzer)"), "{s}");
        assert!(s.contains("impl ShadowDemoUnregistered"), "{s}");
        assert!(s.contains("pub fn label (& self ,) -> String"), "{s}");
        assert!(
            s.contains("pub fn on_something (& self , index : usize ,)"),
            "{s}"
        );
    }

    #[test]
    fn impl_shadow_propagates_item_local_errors() {
        let item_impl: syn::ItemImpl = syn::parse_quote! {
            impl ShadowDemoBadTag {
                fn untagged(&self) {}
            }
        };
        let error = build_component_impl_shadow(&item_impl)
            .expect_err("an untagged method is an item-local error, not a shadow-suppressible one");
        assert!(
            error.contains("overridable") || error.contains("overrides"),
            "{error}"
        );
    }

    /// T7 (no-op shadow shape): the Theme shadow implements `Theme::apply` as a no-op, independent of
    /// any registered Environment Key.
    #[test]
    fn theme_shadow_is_a_noop_theme_impl() {
        let item_struct: syn::ItemStruct = syn::parse_quote! {
            struct ShadowThemeDemo {
                #[theme(value = 1.0)]
                totally_unregistered_key: f32,
            }
        };
        let shadow = build_theme_shadow(&item_struct).expect("theme shadow should build");
        parses_as_items(&shadow);
        let s = shadow.to_string();
        assert!(s.contains("cfg (rust_analyzer)"), "{s}");
        assert!(s.contains("struct ShadowThemeDemo"), "{s}");
        assert!(
            s.contains("impl elwindui :: core :: theme :: Theme for ShadowThemeDemo"),
            "{s}"
        );
        assert!(s.contains("fn apply"), "{s}");
    }
}
