use proc_macro::TokenStream;
use std::collections::HashSet;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Expr, Ident, Path, Token, parenthesized};

mod class;
mod component_class;

/// `#[elwindui::viewmodel] mod foo { struct Foo { #[observable(default = ...)] field: Ty, ... }
/// impl Foo { fn some_action(&self) { ... } } }` — lets a `viewmodel` be written as ordinary Rust
/// (a real `struct` + a real `impl` with real attributes and real `fn` bodies) instead of the
/// the DSL text form's `viewmodel Name { ... }` block, matching how WPF-style MVVM frameworks keep the
/// ViewModel in the host language and reserve markup (here, the DSL's `view { ... }`) for the
/// View. Every `fn`/`async fn` in the `impl` block is itself an action, auto-detected with no
/// separate struct-side declaration — see `elwindui_codegen::attr_frontend` for why the
/// `struct`+`impl` still have to be wrapped in one `mod` (a single attribute-macro invocation only
/// ever sees one annotated item, so both need to arrive together for action bodies to be picked
/// up at all). The DSL text form's `viewmodel` has no equivalent — it only supports
/// `#[observable]`/`#[computed]`; a viewmodel needing actions must use this Rust-native form.
///
/// The `mod` wrapper itself doesn't survive expansion — the generated `struct`/`impl` appear
/// unwrapped at the scope where the `mod` was written.
#[proc_macro_attribute]
pub fn viewmodel(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let item_mod = match syn::parse::<syn::ItemMod>(item) {
        Ok(item_mod) => item_mod,
        Err(e) => {
            let msg = format!(
                "#[elwindui::viewmodel]: expected `mod name {{ struct ... impl ... }}`: {e}"
            );
            return quote::quote! { compile_error!(#msg); }.into();
        }
    };
    match elwindui_codegen::generate_viewmodel_from_item_mod(&item_mod) {
        Ok(tokens) => tokens.into(),
        Err(e) => {
            let msg = format!("#[elwindui::viewmodel]: {e}");
            quote::quote! { compile_error!(#msg); }.into()
        }
    }
}

/// `#[elwindui::store] mod foo { struct Foo { #[observable(default = ...)] field: Ty, ... }
/// impl Foo { fn some_action(&self) { ... } } }` — identical shape to `#[elwindui::viewmodel]` (same
/// `struct`+`impl` frontend, same field vocabulary, see `elwindui_codegen::attr_frontend`), but the
/// resulting type is a process-wide singleton (`Foo::instance() -> Rc<Foo>`) rather than something a
/// `component` holds via `#[bindable]` — see docs/design/runtime/state_management_design.md
/// "Stores". A `view!` elsewhere in the same crate references a store field with a bare,
/// type-qualified path (`Foo.field`), not through an owning field.
#[proc_macro_attribute]
pub fn store(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let item_mod = match syn::parse::<syn::ItemMod>(item) {
        Ok(item_mod) => item_mod,
        Err(e) => {
            let msg =
                format!("#[elwindui::store]: expected `mod name {{ struct ... impl ... }}`: {e}");
            return quote::quote! { compile_error!(#msg); }.into();
        }
    };
    match elwindui_codegen::generate_store_from_item_mod(&item_mod) {
        Ok(tokens) => tokens.into(),
        Err(e) => {
            let msg = format!("#[elwindui::store]: {e}");
            quote::quote! { compile_error!(#msg); }.into()
        }
    }
}

/// `#[elwindui::component(inherits Base)] struct Name { ..fields..,
/// template: template_view!(|alias: Self| { .. }) }` — lets a
/// `component`+`view` pair be written as a single ordinary Rust `struct` instead of the DSL text
/// form's `component Name inherits Base { .. } view Name { .. }` block pair. Ordinary fields become
/// the component's own `#[param]`/`#[prop]`/etc. fields, exactly as in DSL text; exactly one
/// field, typed as a `view! { .. }` or `template_view!(|alias: Target| { .. })` macro invocation, supplies the
/// ordinary composition or typed default template tree. Environment overrides use the generic
/// `EnvironmentContext::set_control_template::<Name>(...)` API.
///
/// `Base` is a bare name (`inherits ContentControl`) when inheriting a builtin, or a full
/// crate-root-qualified path (`inherits crate::ui::LabeledPanel`) when inheriting another
/// `#[elwindui::component]` — mirroring `#[elwindui_macros::class]`'s own `inherits = ..`
/// requirement (`docs/specs/macro_class_spec.md` §7) and for the same reason: this base's own name
/// ends up embedded in generated code that's textually placed wherever the `use`-less qualified
/// form makes it resolvable, and in the `#[class(inherits = ..)]` argument this type ultimately
/// becomes, whose own `__elwindui_inherit_*!` macro chain may expand from a different module
/// entirely. A bare name naming a user-defined base is rejected (`validate::validate_inherits`,
/// Refs #25).
///
/// `view` is never a real macro — it's never invoked, since this attribute macro (which runs
/// before any inner item macro would) replaces the whole annotated `struct` with different code,
/// so `view!`'s tokens never survive into anything Rust itself expands. They're recovered here as
/// plain DSL text instead (`elwindui_codegen::component_frontend`), the same way the (now removed)
/// `elwindui::component!` bang macro treated its whole input as DSL text via `input.to_string()`.
/// See docs/design/tools/codegen_design.md
///
/// Also accepts a companion `#[elwindui::component] impl Name { .. }` (no arguments), holding
/// `#[overridable]`/`#[overrides]` methods — a bare `struct` has nowhere to put a method *body*, so
/// method inheritance uses the same paired-item shape `#[elwindui_macros::class]` does. The `struct`
/// must be declared first; the `impl` expansion emits a second inherent `impl` block with those
/// methods plus the `__base_<name>` shadows a `base::<name>(..)` call rewrites into. See
/// docs/specs/dsl_spec.md §3 and `elwindui_codegen::generate_component_methods_from_item_impl`.
#[proc_macro_attribute]
pub fn component(attr: TokenStream, item: TokenStream) -> TokenStream {
    let scope = item_scope("component", item.clone());
    route_items(expand_component(attr, item), &scope)
}

fn expand_component(attr: TokenStream, item: TokenStream) -> TokenStream {
    // The companion form: `#[elwindui::component] impl Name { .. }`, carrying the
    // `#[overridable]`/`#[overrides]` methods for an already-declared `struct Name`. Tried first
    // because an `impl` never parses as an `ItemStruct`, so there's no ambiguity to resolve.
    if let Ok(item_impl) = syn::parse::<syn::ItemImpl>(item.clone()) {
        if !attr.is_empty() {
            let msg = "#[elwindui::component]: the `impl` form takes no arguments — `inherits Base` belongs on the `struct`";
            return quote::quote! { compile_error!(#msg); }.into();
        }
        // PR #312 contract v3 (D1/D2): the impl of a Component with hand-written storage goes to
        // the `#[class]` layer, like its struct.
        if component_class::is_class_backed_impl(&item_impl) {
            return component_class::expand_impl(item_impl).into();
        }
        if let Some(item_struct) = component_class::late_class_backed_struct(&item_impl) {
            return component_class::expand_late(item_struct, item_impl).into();
        }
        let deferred = component_class::take_deferred_shadow(&item_impl);
        return match elwindui_codegen::generate_component_from_item_impl(&item_impl) {
            Ok(tokens) => quote::quote! { #deferred #tokens }.into(),
            Err(e) => {
                let msg = format!("#[elwindui::component]: {e}");
                quote::quote! { compile_error!(#msg); }.into()
            }
        };
    }
    let args = match component_class::parse_component_args(attr.into()) {
        Ok(args) => args,
        Err(e) => {
            let msg = format!("#[elwindui::component]: {e}");
            return quote::quote! { compile_error!(#msg); }.into();
        }
    };
    // A `trait` item: rejected, `trait_only` was removed by Issue #313.
    if let Ok(item_trait) = syn::parse::<syn::ItemTrait>(item.clone()) {
        return component_class::expand_trait(item_trait).into();
    }
    let item_struct = match syn::parse::<syn::ItemStruct>(item) {
        Ok(item_struct) => item_struct,
        Err(e) => {
            let msg = format!(
                "#[elwindui::component]: expected `struct Name {{ .. }}` or `impl Name {{ .. }}`: {e}"
            );
            return quote::quote! { compile_error!(#msg); }.into();
        }
    };
    match component_class::classify_struct(&args, &item_struct) {
        Ok(true) => return component_class::expand_struct(&args, item_struct).into(),
        Ok(false) => {}
        Err(e) => return e.to_compile_error().into(),
    }
    let base = args.base.as_ref().map(path_to_string);
    match elwindui_codegen::generate_component_from_item_struct(base, &item_struct) {
        // D1 case (iii): only the `impl` decides whether this struct keeps hand-written storage,
        // so its declarative output waits for it.
        Ok(tokens) if component_class::is_undecided_struct(&item_struct) => {
            component_class::defer_struct_shadow(&item_struct.ident.to_string(), &tokens);
            proc_macro::TokenStream::new()
        }
        Ok(tokens) => tokens.into(),
        Err(e) => {
            let msg = format!("#[elwindui::component]: {e}");
            quote::quote! { compile_error!(#msg); }.into()
        }
    }
}

/// Issue #166 (A2): the second phase of `#[elwindui::component] impl Derived {}` when `Derived`
/// inherits a generated Component from another crate. The base's constructor ABI macro answers
/// `@required_params` by invoking this macro with the deferred `impl` item and the base's required
/// constructor input names and the `#[bindable]`s of its class chain
/// (`{ <impl item> } [title, model] [model]`), so the derived Component is generated knowing which
/// inputs to auto-forward and which it can observe. Generated code only.
#[doc(hidden)]
#[proc_macro]
pub fn __component_with_base_params(input: TokenStream) -> TokenStream {
    let item = match input.clone().into_iter().next() {
        Some(proc_macro::TokenTree::Group(item)) => item.stream(),
        _ => TokenStream::new(),
    };
    let scope = item_scope("component_inputs", item);
    match elwindui_codegen::generate_component_with_base_params(input.into()) {
        Ok(tokens) => route_items(tokens.into(), &scope),
        Err(e) => {
            let msg = format!("#[elwindui::component]: {e}");
            quote::quote! { compile_error!(#msg); }.into()
        }
    }
}

/// Builds a typed `ControlTemplate<C>` value from the shared view grammar. The target type and
/// parent alias are declared by the lambda-style header.
#[proc_macro]
pub fn template_view(input: TokenStream) -> TokenStream {
    match elwindui_codegen::generate_template_view_expression(input.into()) {
        Ok(tokens) => elwindui_codegen::macro_route::route_expression(tokens).into(),
        Err(error) => {
            let message = format!("template_view!: {error}");
            quote::quote! { compile_error!(#message); }.into()
        }
    }
}

struct NewArgument {
    name: Ident,
    _colon: Token![:],
    value: Expr,
}

impl Parse for NewArgument {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        if input.peek(Token![=]) {
            return Err(syn::Error::new(
                name.span(),
                "new! arguments must use the name: expression form",
            ));
        }
        let colon = input.parse().map_err(|_| {
            syn::Error::new(
                name.span(),
                "new! arguments must use the name: expression form",
            )
        })?;
        let value = input.parse()?;
        Ok(Self {
            name,
            _colon: colon,
            value,
        })
    }
}

struct NewInput {
    target: Path,
    args: Punctuated<NewArgument, Token![,]>,
}

impl Parse for NewInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let target: Path = input.parse()?;
        let content;
        parenthesized!(content in input);
        let args = content.parse_terminated(NewArgument::parse, Token![,])?;
        if !input.is_empty() {
            return Err(input.error("new! expects one type call: Type(name: expression, ...)"));
        }
        let mut names = HashSet::new();
        for argument in &args {
            if !names.insert(argument.name.to_string()) {
                return Err(syn::Error::new(
                    argument.name.span(),
                    format!("duplicate constructor field '{}' in new!", argument.name),
                ));
            }
        }
        Ok(Self { target, args })
    }
}

#[proc_macro]
pub fn new(input: TokenStream) -> TokenStream {
    let input = match syn::parse::<NewInput>(input) {
        Ok(input) => input,
        Err(error) => return error.into_compile_error().into(),
    };
    let args: Vec<_> = input
        .args
        .into_iter()
        .map(|argument| (argument.name, argument.value))
        .collect();
    match elwindui_codegen::codegen::generate_new_expression(&input.target, &args) {
        Ok(tokens) => elwindui_codegen::macro_route::route_expression(tokens).into(),
        Err(error) => {
            let message = format!("new!: {error}");
            quote::quote! { compile_error!(#message); }.into()
        }
    }
}

/// `#[elwindui::dsl_struct] struct Row { name: String }` — lets a `view!` read the fields of a plain
/// struct (`for row in rows { TextBlock { text: row.name } }`). It adds one getter per field, which
/// returns a copy and is as visible as the field. The struct must have named fields, whose types
/// implement `Clone`.
#[proc_macro_attribute]
pub fn dsl_struct(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let result = syn::parse::<syn::ItemStruct>(item)
        .map_err(|error| format!("expected a `struct Name {{ .. }}`: {error}"))
        .and_then(|item| elwindui_codegen::generate_dsl_struct_from_item_struct(&item));
    match result {
        Ok(tokens) => tokens.into(),
        Err(error) => {
            let message = format!("#[elwindui::dsl_struct]: {error}");
            quote::quote! { compile_error!(#message); }.into()
        }
    }
}

/// `#[elwindui::dsl_enum] enum Name { A, B, C }` — opts a plain Rust `enum` into `view!`'s
/// `match`/`if let` exhaustiveness checking, the same way the DSL text form's own `enum Name { .. }`
/// syntax always got it. Nothing about a bare `enum` item is otherwise visible to any proc-macro
/// (unlike a `#[elwindui::component]`/`#[elwindui::viewmodel]` item), so an opt-in attribute is the
/// only way to register it into the same-crate symbol table a sibling `#[elwindui::component]`'s
/// `view!` is checked against. Every variant must be a bare unit variant (no payload) — the enum
/// body itself passes through unchanged, since it's real Rust, matched with real Rust `match`.
#[proc_macro_attribute]
pub fn dsl_enum(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let item_enum = match syn::parse::<syn::ItemEnum>(item) {
        Ok(item_enum) => item_enum,
        Err(e) => {
            let msg = format!("#[elwindui::dsl_enum]: expected a plain `enum Name {{ .. }}`: {e}");
            return quote::quote! { compile_error!(#msg); }.into();
        }
    };
    match elwindui_codegen::generate_dsl_enum_from_item_enum(&item_enum) {
        Ok(tokens) => tokens.into(),
        Err(e) => {
            let msg = format!("#[elwindui::dsl_enum]: {e}");
            quote::quote! { compile_error!(#msg); }.into()
        }
    }
}

/// Declares a Theme Preset: a batch of Environment value overrides
/// (`docs/specs/theme_environment_spec.md` §3/§4).
///
/// The annotated struct is a schema-only declaration surface — its fields are never stored; each
/// `#[theme(value = ..)]` field's own identifier must match the `name` of an
/// `#[elwindui::environment_key]` declared earlier in the same crate, and the expansion emits a
/// zero-sized marker type implementing `elwindui::core::theme::Theme`.
///
/// # Example
///
/// ```ignore
/// #[elwindui::theme]
/// struct OceanTheme {
///     #[theme(value = Brush::Solid(Color::rgb(0, 166, 200)))]
///     brand: Brush,
/// }
/// ```
#[proc_macro_attribute]
pub fn theme(attr: TokenStream, item: TokenStream) -> TokenStream {
    let item_struct = match syn::parse::<syn::ItemStruct>(item) {
        Ok(item) => item,
        Err(error) => return error.to_compile_error().into(),
    };
    match elwindui_codegen::theme_frontend::generate_theme_from_item_struct(
        attr.into(),
        &item_struct,
    ) {
        Ok(output) => output.into(),
        Err(error) => syn::Error::new_spanned(item_struct, error)
            .to_compile_error()
            .into(),
    }
}

/// Declares a typed Environment Key (`docs/specs/theme_environment_spec.md` §2).
///
/// The annotated item must be a unit struct — it is a marker type, never instantiated. The
/// expansion implements `elwindui::core::environment::EnvironmentKey` for it and registers `name`
/// so a same-crate `#[environment(name)]` field or `EnvironmentScope { name: .. }` override
/// (`docs/specs/dsl_spec.md` §4/§5) can resolve it.
///
/// # Example
///
/// ```ignore
/// #[elwindui::environment_key(
///     name = locale,
///     value = Locale,
///     default = Locale::system()
/// )]
/// pub struct LocaleEnvironment;
/// ```
#[proc_macro_attribute]
pub fn environment_key(attr: TokenStream, item: TokenStream) -> TokenStream {
    let item_struct = match syn::parse::<syn::ItemStruct>(item) {
        Ok(item) => item,
        Err(error) => return error.to_compile_error().into(),
    };
    match elwindui_codegen::environment_frontend::generate_environment_key_from_item_struct(
        attr.into(),
        &item_struct,
    ) {
        Ok(output) => output.into(),
        Err(error) => syn::Error::new_spanned(item_struct, error)
            .to_compile_error()
            .into(),
    }
}

/// Joins `path`'s segments with `::`, ignoring any generic arguments (`inherits` targets are
/// always plain type paths, never generic) — a compact, whitespace-free string
/// (`crate::ui::LabeledPanel`) rather than `quote!`'s spaced-out token rendering
/// (`crate :: ui :: LabeledPanel`), which is both easier to re-split (`component_frontend`'s
/// `rsplit_once("::")`) and friendlier to read back in diagnostics.
fn path_to_string(path: &syn::Path) -> String {
    let mut s = String::new();
    if path.leading_colon.is_some() {
        s.push_str("::");
    }
    for (i, seg) in path.segments.iter().enumerate() {
        if i > 0 {
            s.push_str("::");
        }
        s.push_str(&seg.ident.to_string());
    }
    s
}

/// `#[elwindui_macros::class(inherits = SuperClass, abstract_class, sealed)]`
/// applied to a bare `struct ClassName { .. }` and, separately, a bare `impl ClassName { .. }`
/// (no `for`) — automates the H.2.1a class-hierarchy convention (docs/design/runtime/ui_tree_design.md).
/// See `class::expand`'s own doc comment for the full design and its deliberate simplifications
/// versus a fully generic cross-crate manifest system.
#[proc_macro_attribute]
pub fn class(attr: TokenStream, item: TokenStream) -> TokenStream {
    let scope = item_scope("class", item.clone());
    route_items(class::expand(attr.into(), item.into()).into(), &scope)
}

/// Defines the process entry point for an elwindui application.
///
/// The application runtime needs to be initialized before a UI thread is entered, but the
/// platform-specific event loop must own construction of the first native controls.  Moving the
/// user's body into `application::run` makes that ordering explicit without exposing it in every
/// application.
#[proc_macro_attribute]
pub fn main(attr: TokenStream, item: TokenStream) -> TokenStream {
    if !attr.is_empty() {
        return syn::Error::new_spanned(
            proc_macro2::TokenStream::from(attr),
            "#[elwindui::main] does not accept arguments",
        )
        .into_compile_error()
        .into();
    }

    let function = match syn::parse::<syn::ItemFn>(item) {
        Ok(function) => function,
        Err(error) => return error.into_compile_error().into(),
    };

    let mut errors: Option<syn::Error> = None;
    let mut reject = |span: proc_macro2::Span, message: &str| {
        let error = syn::Error::new(span, message);
        if let Some(existing) = &mut errors {
            existing.combine(error);
        } else {
            errors = Some(error);
        }
    };
    if function.sig.ident != "main" {
        reject(
            function.sig.ident.span(),
            "#[elwindui::main] can only be applied to `fn main()`",
        );
    }
    if !function.sig.inputs.is_empty() {
        reject(
            function.sig.inputs.span(),
            "#[elwindui::main] requires a `main` function without arguments",
        );
    }
    if function.sig.asyncness.is_some() {
        reject(
            function.sig.asyncness.span(),
            "#[elwindui::main] does not support `async fn`",
        );
    }
    if !matches!(function.sig.output, syn::ReturnType::Default) {
        reject(
            function.sig.output.span(),
            "#[elwindui::main] requires `fn main()` to return `()`",
        );
    }
    if !function.sig.generics.params.is_empty() || function.sig.generics.where_clause.is_some() {
        reject(
            function.sig.generics.span(),
            "#[elwindui::main] does not support generics or a where clause",
        );
    }
    if function.sig.abi.is_some() {
        reject(
            function.sig.abi.span(),
            "#[elwindui::main] does not support an extern ABI",
        );
    }
    if function.sig.variadic.is_some() {
        reject(
            function.sig.variadic.span(),
            "#[elwindui::main] does not support variadic functions",
        );
    }
    if function.sig.constness.is_some() {
        reject(
            function.sig.constness.span(),
            "#[elwindui::main] does not support const functions",
        );
    }
    if let Some(errors) = errors {
        return errors.into_compile_error().into();
    }

    let attrs = function.attrs;
    let block = function.block;
    quote::quote! {
        #(#attrs)*
        fn main() {
            if let Err(error) = ::elwindui::init() {
                panic!("initialize elwindui: {error:?}");
            }
            // Installed before `application::run` so it's available to any `#[async_computed]`
            // recompute or user code that runs once the UI event loop is up. Kept alive in this
            // local binding for the rest of `main`'s scope, which does not return until
            // `application::run` does (at process exit) — see
            // `elwindui_core::task::install_background_runtime`'s own doc comment.
            let __elwindui_background_runtime = ::elwindui::core::task::install_background_runtime();
            ::elwindui::application::run(move || #block);
        }
    }
    .into()
}

#[cfg(test)]
mod new_parser_tests {
    use super::NewInput;

    #[test]
    fn accepts_qualified_named_arguments_in_free_order() {
        let input: NewInput = syn::parse_str(
            "some_alias::widgets::Card(count: if enabled { 1 } else { 0 }, title: label,)",
        )
        .expect("new! should accept qualified named arguments and a trailing comma");

        assert_eq!(input.target.segments.last().unwrap().ident, "Card");
        assert_eq!(input.args.len(), 2);
        assert_eq!(input.args[0].name, "count");
        assert_eq!(input.args[1].name, "title");
    }

    #[test]
    fn rejects_duplicate_and_non_named_argument_forms() {
        let duplicate = match syn::parse_str::<NewInput>("Card(title: first, title: second)") {
            Ok(_) => panic!("duplicate fields must be rejected before codegen"),
            Err(error) => error,
        };
        assert!(
            duplicate
                .to_string()
                .contains("duplicate constructor field")
        );

        assert!(syn::parse_str::<NewInput>("Card(title = value)").is_err());
        assert!(syn::parse_str::<NewInput>("Card(value)").is_err());
        assert!(syn::parse_str::<NewInput>("Card(title: value) { child }").is_err());
    }
}

/// Routes the calls that a finished expansion makes to generated macros (Issue #143).
fn route_items(tokens: TokenStream, scope: &str) -> TokenStream {
    elwindui_codegen::macro_route::route_items(tokens.into(), scope).into()
}

/// A name for the expansion of `attribute` on `item`, which no other expansion in the same module
/// has: the attribute, `struct` or `impl`, and the type's name.
fn item_scope(attribute: &str, item: TokenStream) -> String {
    use proc_macro::TokenTree;
    let mut kind = "";
    let mut name = None;
    // The depth inside the parameters of `impl<T: Fn() -> u8> Name<T>`.
    let mut depth = 0;
    let mut previous = ' ';
    for token in item {
        let mut punct = ' ';
        match token {
            TokenTree::Ident(ident) if kind.is_empty() => match ident.to_string().as_str() {
                "struct" => kind = "struct",
                "impl" => kind = "impl",
                _ => {}
            },
            // The last name of `impl path::Name`.
            TokenTree::Ident(ident) if depth == 0 => name = Some(ident.to_string()),
            TokenTree::Punct(token) if !kind.is_empty() => {
                punct = token.as_char();
                match punct {
                    ':' => {}
                    _ if name.is_some() => break,
                    '<' => depth += 1,
                    '>' if previous != '-' => depth -= 1,
                    _ => {}
                }
            }
            TokenTree::Group(_) if name.is_some() => break,
            // A type that a `macro_rules!` passed as one fragment.
            TokenTree::Group(group)
                if !kind.is_empty() && group.delimiter() == proc_macro::Delimiter::None =>
            {
                name = group
                    .stream()
                    .into_iter()
                    .last()
                    .map(|last| last.to_string());
            }
            _ => {}
        }
        previous = punct;
    }
    format!("{attribute}_{kind}_{}", name.unwrap_or_default())
}
