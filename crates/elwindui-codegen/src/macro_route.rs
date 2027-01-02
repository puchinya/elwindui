//! How generated code reaches the `#[macro_export]` macros that `#[class]` and `#[component]`
//! generate (Issue #143).
//!
//! rustc denies naming a macro-expanded `#[macro_export]` macro of the *same* crate by its
//! crate-root path (`crate::__elwindui_props_Foo!`, or `$crate::` when the expansion is in the
//! defining crate), and only the user's crate root can silence that. It does not deny reaching the
//! macro through a module that globs the crate root. So every expansion that calls a same-crate
//! macro carries one such module, its *entrance*:
//!
//! ```text
//! mod __elwindui_root_component_Card { pub(crate) use crate::*; }
//! __elwindui_root_component_Card::__elwindui_props_Base!(
//!     @set [__elwindui_root_component_Card] recv, spacing, 4.0
//! )
//! ```
//!
//! An exported macro cannot know the entrance it was called through, so the caller passes it in
//! brackets and the body calls itself and the other macros of its crate through it. Another crate
//! passes what it can name:
//!
//! - the entrance in the class's own module (`<path>::__elwindui_shape_of_Foo::__elwindui_root`),
//!   when it calls the macro there, for a base class;
//! - `elwindui::core` itself, which is always the root of the crate that defines its macros;
//! - otherwise nothing: it puts `@extern` first, and the macro passes its own `$crate`, which is not
//!   denied there. That costs one more expansion.
//!
//! `extern crate self as me;` makes `me::Foo` this crate's own, or another crate's that this crate
//! re-exports. [`self_aliases`] finds those names. The call then goes through the entrance and
//! passes both it and this crate's name after `@extern`; the macro takes the entrance if it was
//! generated in the crate of that name, and its `$crate` otherwise.
//!
//! The generators write `crate::__elwindui_..!(..)` and `$crate::__elwindui_..!(..)` and know
//! nothing of this; [`route_items`] and [`route_expression`] rewrite the finished expansion once.

use proc_macro2::{Delimiter, Group, Ident, Spacing, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote};
use std::sync::OnceLock;

/// The prefix of an entrance module's name.
const ENTRANCE_PREFIX: &str = "__elwindui_root_";
/// The module that re-exports, beside a class, the macros of its struct half.
const CLASS_MODULE_PREFIX: &str = "__elwindui_shape_of_";
const CLASS_MODULE_ENTRANCE: &str = "__elwindui_root";

/// The name of the macro parameter that holds the entrance.
pub fn entrance_parameter() -> Ident {
    Ident::new("__elwindui_root", Span::call_site())
}

/// The type whose macro `name` is, if that macro takes an entrance. The macros of the inherit chain
/// (`__elwindui_inherit_*` and its companions) take the path of their class's own module instead,
/// which `#[class]` writes itself.
fn type_of_macro(name: &str) -> Option<&str> {
    [
        "__elwindui_props_",
        "__elwindui_ctor_",
        "__elwindui_template_capabilities_",
    ]
    .iter()
    .find_map(|prefix| name.strip_prefix(prefix))
}

/// A same-crate macro that takes no argument but is still named from the crate root.
fn takes_nothing(name: &str) -> bool {
    name.starts_with("__elwindui_check_not_sealed_")
}

/// What tells this crate from another in an exported macro: see [`Route::Alias`].
fn crate_name() -> Ident {
    let name = crate::component_frontend::compiling_crate_key().replace('-', "_");
    Ident::new(&format!("__elwindui_crate_{name}"), Span::call_site())
}

/// The command line of rustc, in whose process this runs. rust-analyzer's proc-macro server has its
/// own, which names no source file.
fn rustc_arguments() -> Vec<String> {
    std::env::args()
        .skip(1)
        .flat_map(|argument| {
            // A command line that is too long is passed in a file, one argument a line.
            let listed = argument.strip_prefix('@').map(std::fs::read_to_string);
            match listed.and_then(Result::ok) {
                Some(listed) => listed.lines().map(str::to_string).collect(),
                None => vec![argument],
            }
        })
        .collect()
}

/// Whether rustc is expanding, and not rust-analyzer, whose process has no crate on its command
/// line.
pub(crate) fn is_rustc() -> bool {
    static RUSTC: OnceLock<bool> = OnceLock::new();
    *RUSTC.get_or_init(|| {
        rustc_arguments()
            .iter()
            .any(|argument| argument.ends_with(".rs"))
    })
}

/// The `Deref` to the base by which rust-analyzer finds the methods of the bases. `Target` is a
/// parameter that a private trait fixes, because the base may be less visible than the class, and
/// an associated type may not name such a type (E0446).
pub fn base_deref(
    class: &Ident,
    generics: &syn::Generics,
    base: &TokenStream,
    body: TokenStream,
) -> TokenStream {
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    let mut with_base = generics.clone();
    with_base.params.push(syn::parse_quote!(__ElwinduiBase));
    with_base
        .make_where_clause()
        .predicates
        .push(syn::parse_quote!(Self: __ElwinduiInherits<Base = __ElwinduiBase>));
    let (deref_generics, _, deref_where) = with_base.split_for_impl();
    quote! {
        const _: () = {
            trait __ElwinduiInherits {
                type Base;
                fn base(&self) -> &Self::Base;
            }
            impl #impl_generics __ElwinduiInherits for #class #ty_generics #where_clause {
                type Base = #base;
                fn base(&self) -> &Self::Base { #body }
            }
            impl #deref_generics std::ops::Deref for #class #ty_generics #deref_where {
                type Target = __ElwinduiBase;
                fn deref(&self) -> &Self::Target { __ElwinduiInherits::base(self) }
            }
        };
    }
}

/// Whether a path that starts with `name` leads into this crate, as far as the name tells. A name
/// that a `use` gave is not known.
pub fn names_this_crate(name: &Ident) -> bool {
    name == "crate"
        || name == "self"
        || name == "super"
        || self_aliases().iter().any(|alias| name == alias)
}

/// The names that `extern crate self as me;` gives this crate at its root, the source file that
/// rustc was started with. rust-analyzer does not deny what the names are needed for.
fn self_aliases() -> &'static [String] {
    static ALIASES: OnceLock<Vec<String>> = OnceLock::new();
    ALIASES.get_or_init(|| {
        let mut arguments = rustc_arguments().into_iter();
        let root = arguments.find(|argument| argument.ends_with(".rs"));
        root.and_then(|root| std::fs::read_to_string(root).ok())
            .map(|source| self_aliases_in(&source))
            .unwrap_or_default()
    })
}

fn self_aliases_in(source: &str) -> Vec<String> {
    let items = syn::parse_file(source).map_or_else(|_| Vec::new(), |file| file.items);
    items
        .into_iter()
        .filter_map(|item| match item {
            syn::Item::ExternCrate(item) if item.ident == "self" => {
                item.rename.map(|(_, name)| name.to_string())
            }
            _ => None,
        })
        .collect()
}

/// Routes the macro calls of an expansion in item position. `scope` names the expansion: it must
/// differ between two expansions in the same module.
pub fn route_items(tokens: TokenStream, scope: &str) -> TokenStream {
    let mut router = Router::new(scope);
    let routed = router.stream(tokens.clone()).unwrap_or(tokens);
    let module = router.entrance_module();
    quote! { #routed #module }
}

/// Routes the macro calls of an expansion in expression position.
pub fn route_expression(tokens: TokenStream) -> TokenStream {
    let mut router = Router::new("expression");
    let routed = router.stream(tokens.clone()).unwrap_or(tokens);
    match router.entrance_module() {
        Some(module) => quote! {{ #module #routed }},
        None => routed,
    }
}

/// A name for the expansion of `attribute` on `item`, which no other expansion in the same module
/// has: the attribute, `struct` or `impl`, and the type's name.
pub fn item_scope(attribute: &str, item: TokenStream) -> String {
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
            // `impl Name where ..`
            TokenTree::Ident(ident) if ident == "where" => break,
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
            TokenTree::Group(group) if !kind.is_empty() && group.delimiter() == Delimiter::None => {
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

/// In a class's own module: the same module of the class it inherits.
pub fn parent_module_ident() -> Ident {
    Ident::new("__elwindui_parent", Span::call_site())
}

/// In a class's own module: the class itself.
pub fn concrete_alias_ident() -> Ident {
    Ident::new("__ElwindUIConcrete", Span::call_site())
}

/// Names the class itself in its own module. An alias and not a re-export, so that the class may be
/// less visible than the module.
pub fn concrete_alias(class_name: &syn::Ident, generics: &syn::Generics) -> TokenStream {
    let alias = concrete_alias_ident();
    // An alias does not enforce bounds, and rustc warns about them.
    let parameters = generics.params.iter().map(|parameter| match parameter {
        syn::GenericParam::Lifetime(parameter) => parameter.lifetime.to_token_stream(),
        syn::GenericParam::Type(parameter) => parameter.ident.to_token_stream(),
        syn::GenericParam::Const(parameter) => {
            let (name, ty) = (&parameter.ident, &parameter.ty);
            quote! { const #name: #ty }
        }
    });
    let (_, arguments, _) = generics.split_for_impl();
    quote! {
        #[allow(dead_code)]
        pub type #alias<#(#parameters),*> = super::#class_name #arguments;
    }
}

/// Beside a class: the module of the class it inherits, where that path is valid as written. The
/// class's own module re-exports it as `parent_module_ident`.
pub fn parent_link_ident(class_name: &str) -> Ident {
    Ident::new(
        &format!("__elwindui_parent_of_{class_name}"),
        Span::call_site(),
    )
}

/// PR #164 final remediation round (finding A5): the wrapper "bound" trait every non-`sealed`
/// class generates alongside `__ElwindUIOwnExt`, reached the same way through its own wrapper
/// module (`ancestor_own_trait_bound`). `__ElwindUIOwnExtBound<..>` is declared with *exactly* the
/// same generic parameter list as the class's own struct declaration (`impl_generics`), with a
/// supertrait bound to its generated `{ClassName}Ext` and a blanket impl for every implementor.
///
/// A descendant referencing `<ancestor's wrapper>::__ElwindUIOwnExtBound<exactly the trailing
/// generic arguments its own `inherits = Ancestor<Args>` argument already carries>` therefore never
/// needs to guess whether those arguments apply to the real trait — the arity is always correct by
/// construction (Rust requires `Args` to already match the ancestor struct's own parameter count).
///
/// This exists specifically because Rust does not permit a macro invocation in supertrait-bound
/// position (confirmed: `trait X: some_macro!() {}` does not parse) — the macro-expansion-time
/// "apply-or-ignore" policy this remediation otherwise uses for *dispatch routing*
/// (`own_ext_policy_ident`, `own_ext_policy_path`) cannot be used for a supertrait bound, which is
/// resolved at this class's own proc-macro time and therefore needs a genuinely proc-macro-time
/// answer — this wrapper trait is that answer, and (unlike the same-crate-registry heuristic it
/// replaces at this one call site, `expand_impl`'s ordinary-class `bound` computation) is correct
/// cross-crate with no registry involved at all.
/// Parameterized by `bare_name` (unlike `own_ext_alias_ident`'s fixed `__ElwindUIOwnExt`): unlike a
/// `pub use .. as X;` alias (scoped to its own, per-class wrapper module, so a fixed name never
/// collides across different classes), this is a genuine `pub trait`/`impl` pair declared directly
/// alongside the ancestor's own struct/trait declaration, in the *same* enclosing module — a fixed
/// name here would collide (`E0428`) the moment two different classes share that module (confirmed
/// empirically against every real class declared in `testsupport.rs`).
pub fn own_ext_bound_trait_ident(bare_name: &str) -> Ident {
    format_ident!("__ElwindUIOwnExtBound_{bare_name}")
}

/// PR #164 final remediation round (finding A5): the stable, per-ancestor "own-ext application
/// policy" macro every non-`sealed` class generates alongside `__ElwindUIOwnExt`/
/// `__ElwindUIOwnExtBound` — it receives a descendant's own trailing `inherits = Ancestor<Args>`
/// generic arguments at *macro-expansion* time (correctly cross-crate, with no registry lookup) and
/// hands them back to the descendant's continuation macro, which applies them to the ancestor's
/// own `{ClassName}Ext` when routing dispatch (the `impl <ancestor's trait> for <descendant>`
/// `build_inherit_macros` generates).
///
/// Invocation protocol (see `own_ext_policy_path`'s own doc comment for the exact call shape): the
/// caller (a descendant naming this ancestor via `inherits = ..`) first defines a *fresh*,
/// uniquely-named, `#[macro_export]`'d continuation macro at its own call site — one whose single
/// arm is `([$($OwnTrait:tt)*]) => { <splice $($OwnTrait)* into the one place the resolved trait
/// belongs, e.g. the entry-macro invocation this whole thing is routing into> };` — then invokes
/// `<ancestor's wrapper>::__elwindui_apply_own_ext_<bare_name>!($cont; [$($concrete_args:tt)*]);`
/// with that continuation's own path and *only* the trailing generic-argument tokens from its own
/// `inherits = Ancestor<Args>` (never a full path). The policy macro echoes them back,
/// `$cont!( [ $($args)* ] );`. The caller's continuation macro already has the correct,
/// always-known-at-proc-macro-time prefix baked in (`<ancestor's wrapper>::__ElwindUIOwnExt`).
pub fn own_ext_policy_ident(bare_name: &str) -> Ident {
    format_ident!("__elwindui_apply_own_ext_{bare_name}")
}

/// `ContentControl` -> `__elwindui_check_not_sealed_ContentControl`: see `#[sealed]`'s own handling
/// in `build_sealed_check_macro`/`expand_impl`.
pub fn sealed_check_ident(bare_name: &str) -> Ident {
    format_ident!("__elwindui_check_not_sealed_{}", bare_name)
}

/// The macros of a class that a class inheriting it calls while it is expanded: the check that it is
/// not sealed, and the own-ext policy, which also writes the derived class's own module.
pub fn inheritance_macros(class_name: &str) -> [TokenStream; 2] {
    let sealed = sealed_check_ident(class_name);
    let policy = own_ext_policy_ident(class_name);
    let sealed_macro = quote! {
        #[doc(hidden)]
        #[macro_export]
        macro_rules! #sealed {
            () => {};
        }
    };
    let policy_macro = quote! {
        #[doc(hidden)]
        #[macro_export]
        macro_rules! #policy {
            // A derived class's own module, and its link to this one. Written from here, a wrong
            // path to this class is reported as its missing macros, not as an import.
            (@link [$($module:tt)*] $link:ident; $($derived_module:tt)*) => {
                #[doc(hidden)]
                #[allow(unused_imports)]
                pub use $($module)* as $link;
                $($derived_module)*
            };
            ($cont:path; [$($args:tt)*]) => {
                $cont!( [ $($args)* ] );
            };
            ($cont:path, [$($entrance:tt)*] $SubType:ty; [$($args:tt)*]; $($unmatched:tt)*) => {
                $cont!( [$($entrance)*] $SubType, [ $($args)* ]; $($unmatched)* );
            };
        }
    };
    [sealed_macro, policy_macro]
}

/// The module that a class's own module (`__elwindui_shape_of_Foo`) offers as the entrance to its
/// crate. Another crate names it there, whatever it calls the crate.
pub fn class_module_entrance() -> TokenStream {
    let name = Ident::new(CLASS_MODULE_ENTRANCE, Span::call_site());
    quote! {
        #[doc(hidden)]
        #[allow(unused_imports)]
        pub mod #name {
            pub use crate::*;
        }
    }
}

struct Router {
    entrance: String,
    /// The span of the first same-crate call, once there is one.
    used: Option<Span>,
    /// Other names of this crate.
    aliases: &'static [String],
}

/// What a path before a generated macro's name leads to.
enum Route {
    /// This crate, from an expansion.
    Entrance(Span),
    /// The macro's own crate, from the body of an exported macro.
    Parameter,
    /// `elwindui::core`, the root of the crate that defines the framework's macros.
    Framework(Vec<TokenTree>),
    /// A class's own module in another crate, which offers the entrance.
    ClassModule,
    /// This crate under another name, whose macro may be one that it re-exports.
    Alias(Span),
    /// Another crate, by a path that need not be the defining crate's root.
    OtherCrate,
}

impl Router {
    fn new(scope: &str) -> Self {
        let scope = scope.replace("r#", "");
        Self {
            entrance: format!("{ENTRANCE_PREFIX}{scope}"),
            used: None,
            aliases: self_aliases(),
        }
    }

    fn entrance_module(&self) -> Option<TokenStream> {
        self.used.map(|span| {
            let name = Ident::new(&self.entrance, span);
            let root = Ident::new("crate", span);
            quote! {
                #[doc(hidden)]
                #[allow(unused_imports, non_snake_case)]
                mod #name {
                    pub(crate) use #root::*;
                }
            }
        })
    }

    /// `tokens` with its calls routed, or `None` when it holds none (the caller then keeps the
    /// original, whose groups have their exact spans).
    fn stream(&mut self, tokens: TokenStream) -> Option<TokenStream> {
        let input: Vec<TokenTree> = tokens.into_iter().collect();
        let mut out: Vec<TokenTree> = Vec::with_capacity(input.len());
        let mut changed = false;
        let mut index = 0;
        while index < input.len() {
            let token = &input[index];
            index += 1;
            let name = match token {
                TokenTree::Group(group) => {
                    match self.stream(group.stream()) {
                        Some(routed) => {
                            changed = true;
                            out.push(regroup(group, routed));
                        }
                        None => out.push(token.clone()),
                    }
                    continue;
                }
                TokenTree::Ident(name) => name,
                _ => {
                    out.push(token.clone());
                    continue;
                }
            };
            let text = name.to_string();
            if type_of_macro(&text).is_none() && !takes_nothing(&text) {
                out.push(token.clone());
                continue;
            }
            if is_macro_rules_bang(&out) {
                out.push(token.clone());
                if let Some(TokenTree::Group(arms)) = input.get(index) {
                    index += 1;
                    changed = true;
                    let body = self.stream(arms.stream()).unwrap_or(arms.stream());
                    out.push(regroup(arms, take_entrance(name, body)));
                }
                continue;
            }
            let Some((start, route)) = route_of(&out, self.aliases) else {
                out.push(token.clone());
                continue;
            };
            let arguments = match &input[index..] {
                [TokenTree::Punct(bang), TokenTree::Group(arguments), ..]
                    if bang.as_char() == '!' =>
                {
                    Some((bang.clone(), arguments))
                }
                _ => None,
            };
            let mut first = None;
            let mut by_alias = None;
            let entrance = match route {
                Route::Entrance(span) => {
                    self.used.get_or_insert(span);
                    let entrance = Ident::new(&self.entrance, span);
                    Some(entrance.into_token_stream())
                }
                Route::Parameter => {
                    let parameter = entrance_parameter();
                    Some(quote! { $($#parameter)* })
                }
                Route::Framework(path) => Some(path.into_iter().collect()),
                Route::ClassModule => {
                    let path: TokenStream = out[start..].iter().cloned().collect();
                    let root = Ident::new(CLASS_MODULE_ENTRANCE, Span::call_site());
                    first = Some(bracketed(quote! { #path #root }));
                    None
                }
                Route::Alias(span) => {
                    self.used.get_or_insert(span);
                    let entrance = Ident::new(&self.entrance, span);
                    let this = crate_name();
                    by_alias = Some(quote! { @extern #this [#entrance] });
                    Some(entrance.into_token_stream())
                }
                Route::OtherCrate => None,
            };
            if let Some(entrance) = &entrance {
                changed = true;
                out.truncate(start);
                out.extend(entrance.clone());
                out.extend(quote! { :: });
            }
            out.push(token.clone());
            let Some((bang, arguments)) = arguments else {
                continue;
            };
            index += 2;
            out.push(bang.into());
            let inner = match self.stream(arguments.stream()) {
                Some(routed) => routed,
                None => arguments.stream(),
            };
            let passed = if takes_nothing(&text) {
                inner
            } else {
                match (entrance.map(bracketed), first) {
                    _ if by_alias.is_some() => quote! { #by_alias #inner },
                    (Some(entrance), _) => pass_entrance(entrance, inner),
                    (None, Some(entrance)) => pass_entrance(entrance, inner),
                    (None, None) if starts_with_extern(&inner) => inner,
                    (None, None) => quote! { @extern #inner },
                }
            };
            changed = true;
            out.push(regroup(arguments, passed));
        }
        changed.then(|| out.into_iter().collect())
    }
}

fn regroup(group: &Group, tokens: TokenStream) -> TokenTree {
    let mut new = Group::new(group.delimiter(), tokens);
    new.set_span(group.span());
    new.into()
}

fn is_punct(token: Option<&TokenTree>, expected: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == expected)
}

fn is_macro_rules_bang(before: &[TokenTree]) -> bool {
    matches!(before, [.., TokenTree::Ident(keyword), TokenTree::Punct(bang)]
        if keyword == "macro_rules" && bang.as_char() == '!')
}

/// Reads the path that ends `before` (`crate::ui::`, `$crate::`, `elwindui::core::`): where it
/// starts, and what it leads to. `None` for a name without a path, and for a path that is already
/// routed.
fn route_of(before: &[TokenTree], aliases: &[String]) -> Option<(usize, Route)> {
    let mut start = before.len();
    let mut names: Vec<&Ident> = Vec::new();
    while start >= 2 && is_punct(before.get(start - 1), ':') && is_punct(before.get(start - 2), ':')
    {
        match start.checked_sub(3).map(|at| &before[at]) {
            Some(TokenTree::Ident(name)) if is_path_segment(name) => {
                names.push(name);
                start -= 3;
            }
            // `::some_crate::`
            _ if !names.is_empty() => {
                start -= 2;
                break;
            }
            _ => break,
        }
    }
    let (first, last) = (names.last()?, names.first()?);
    if first.to_string().starts_with(ENTRANCE_PREFIX) {
        return None;
    }
    let in_class_module = last.to_string().starts_with(CLASS_MODULE_PREFIX);
    let of_this_crate = names.len() == 1 || in_class_module;
    if *first == "crate" && of_this_crate {
        if start >= 1 && is_punct(before.get(start - 1), '$') {
            return Some((start - 1, Route::Parameter));
        }
        return Some((start, Route::Entrance(first.span())));
    }
    if names.len() == 2 && *first == "elwindui" && *last == "core" {
        let path = before[start..before.len() - 2].to_vec();
        return Some((start, Route::Framework(path)));
    }
    if in_class_module {
        return Some((start, Route::ClassModule));
    }
    if names.len() == 1 && aliases.iter().any(|alias| *first == alias) {
        return Some((start, Route::Alias(first.span())));
    }
    Some((start, Route::OtherCrate))
}

/// Not a keyword before a path that starts with `::`.
fn is_path_segment(name: &Ident) -> bool {
    *name == "crate"
        || *name == "self"
        || *name == "super"
        || syn::parse2::<Ident>(name.to_token_stream()).is_ok()
}

fn bracketed(tokens: TokenStream) -> TokenTree {
    Group::new(Delimiter::Bracket, tokens).into()
}

fn starts_with_extern(arguments: &TokenStream) -> bool {
    let mut arguments = arguments.clone().into_iter();
    is_punct(arguments.next().as_ref(), '@')
        && matches!(arguments.next(), Some(TokenTree::Ident(name)) if name == "extern")
}

/// The arguments of a call, with the entrance in them: after the name, so that a wrong arm is
/// rejected by its first token. A generated item that is itself an attribute's input (`#[class]` on
/// a generated struct) goes through here once for each of the two expansions.
fn pass_entrance(entrance: TokenTree, arguments: TokenStream) -> TokenStream {
    let third = arguments.clone().into_iter().nth(2);
    let passed = matches!(&third, Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Bracket)
        && third.map(|third| third.to_string()) == Some(entrance.to_string());
    if passed || starts_with_extern(&arguments) {
        return arguments;
    }
    after_name(arguments, entrance)
}

/// `@name rest` with `inserted` between the two.
fn after_name(tokens: TokenStream, inserted: TokenTree) -> TokenStream {
    let mut tokens = tokens.into_iter().peekable();
    if !is_punct(tokens.peek(), '@') {
        return tokens.collect();
    }
    let mut out: TokenStream = tokens.by_ref().take(2).collect();
    out.extend([inserted]);
    out.extend(tokens);
    out
}

/// The arms of a generated macro, made to take the entrance.
fn take_entrance(name: &Ident, arms: TokenStream) -> TokenStream {
    let parameter = entrance_parameter();
    let this = crate_name();
    // `$crate` is not denied here: only another crate reaches these arms.
    let mut out = quote! {
        (@extern #this [$($#parameter:tt)*] @$__elwindui_arm:ident $($__elwindui_rest:tt)*) => {
            $($#parameter)*::#name! { @$__elwindui_arm [$($#parameter)*] $($__elwindui_rest)* }
        };
        (@extern $($__elwindui_other:ident [$($#parameter:tt)*])? @$__elwindui_arm:ident $($__elwindui_rest:tt)*) => {
            $crate::#name! { @$__elwindui_arm [$crate] $($__elwindui_rest)* }
        };
    };
    let mut matcher = true;
    for token in arms {
        match &token {
            TokenTree::Group(group) if matcher => {
                matcher = false;
                let pattern = bracketed(quote! { $($#parameter:tt)* });
                let routed = after_name(group.stream(), pattern);
                out.extend([regroup(group, routed)]);
                continue;
            }
            TokenTree::Punct(punct)
                if punct.as_char() == ';' && punct.spacing() == Spacing::Alone =>
            {
                matcher = true;
            }
            _ => {}
        }
        out.extend([token]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(tokens: TokenStream) -> String {
        route_items(tokens, "component_Card").to_string()
    }

    fn with_entrance(tokens: TokenStream) -> String {
        quote! {
            #tokens
            #[doc(hidden)]
            #[allow(unused_imports, non_snake_case)]
            mod __elwindui_root_component_Card {
                pub(crate) use crate::*;
            }
        }
        .to_string()
    }

    #[test]
    fn a_same_crate_call_goes_through_the_entrance() {
        assert_eq!(
            items(quote! {
                fn f() { crate::__elwindui_props_Base!(@set recv, a, crate::__elwindui_ctor_B!(@new B)); }
            }),
            with_entrance(quote! {
                fn f() {
                    __elwindui_root_component_Card::__elwindui_props_Base!(
                        @set [__elwindui_root_component_Card] recv, a,
                        __elwindui_root_component_Card::__elwindui_ctor_B!(
                            @new [__elwindui_root_component_Card] B
                        )
                    );
                }
            })
        );
    }

    #[test]
    fn a_class_module_of_this_crate_need_not_be_visible() {
        assert_eq!(
            items(quote! {
                crate::a::private::__elwindui_shape_of_Base::__elwindui_props_Base!(@set r, a, 1);
            }),
            with_entrance(quote! {
                __elwindui_root_component_Card::__elwindui_props_Base!(
                    @set [__elwindui_root_component_Card] r, a, 1
                );
            })
        );
    }

    #[test]
    fn the_inherit_chain_is_left_alone() {
        let chain = quote! {
            crate::a::__elwindui_macros_of_Base::__elwindui_inherit_Base!([crate::a] Card; x);
            other::__elwindui_macros_of_Foo::__elwindui_apply_own_ext_Foo!(k; []);
        };
        assert_eq!(items(chain.clone()), chain.to_string());
    }

    #[test]
    fn a_call_to_another_crate_passes_that_crate() {
        assert_eq!(
            items(quote! {
                elwindui::core::__elwindui_props_Button!(@set b, text, "x");
                ::other::__elwindui_ctor_Foo!(@new other::Foo, props = []);
                other::ui::__elwindui_shape_of_Foo::__elwindui_props_Foo!(@clear b, text);
            }),
            quote! {
                elwindui::core::__elwindui_props_Button!(@set [elwindui::core] b, text, "x");
                ::other::__elwindui_ctor_Foo!(@extern @new other::Foo, props = []);
                other::ui::__elwindui_shape_of_Foo::__elwindui_props_Foo!(
                    @clear [other::ui::__elwindui_shape_of_Foo::__elwindui_root] b, text
                );
            }
            .to_string()
        );
    }

    #[test]
    fn a_leading_path_separator_belongs_to_the_path() {
        assert_eq!(
            items(quote! {
                return ::other::__elwindui_shape_of_Foo::__elwindui_props_Foo!(@clear b, text);
            }),
            quote! {
                return ::other::__elwindui_shape_of_Foo::__elwindui_props_Foo!(
                    @clear [::other::__elwindui_shape_of_Foo::__elwindui_root] b, text
                );
            }
            .to_string()
        );
    }

    #[test]
    fn another_name_of_this_crate_goes_through_the_entrance() {
        let mut router = Router::new("component_Card");
        router.aliases = Box::leak(Box::new(["me".to_string()]));
        let routed = |router: &mut Router, tokens| router.stream(tokens).unwrap().to_string();
        let this = crate_name();
        let expected = quote! {
            __elwindui_root_component_Card::__elwindui_ctor_A!(
                @extern #this [__elwindui_root_component_Card] @new me::A
            )
        };
        for call in [
            quote! { me::__elwindui_ctor_A!(@new me::A) },
            quote! { ::me::__elwindui_ctor_A!(@new me::A) },
        ] {
            assert_eq!(routed(&mut router, call), expected.to_string());
        }
        let other = quote! { you::__elwindui_ctor_A!(@new you::A) };
        assert_eq!(
            routed(&mut router, other),
            quote! { you::__elwindui_ctor_A!(@extern @new you::A) }.to_string()
        );
    }

    #[test]
    fn the_other_names_of_this_crate_are_read_from_its_root() {
        let source = "//! Docs\nextern crate alloc;\nextern crate self as me;\nmod a { extern crate self as inner; }\n#[cfg(test)] extern crate self as r#you;";
        assert_eq!(self_aliases_in(source), ["me", "r#you"]);
        assert!(self_aliases_in("use crate::a; // extern crate self as me;").is_empty());
    }

    #[test]
    fn an_expansion_is_named_after_its_type() {
        let scope = |item: TokenStream| item_scope("class", item);
        assert_eq!(
            scope(quote! { pub(crate) struct Card<T>(T); }),
            "class_struct_Card"
        );
        assert_eq!(
            scope(quote! { struct Card where i32: Copy {} }),
            "class_struct_Card"
        );
        assert_eq!(
            scope(quote! { impl Card where i32: Copy {} }),
            "class_impl_Card"
        );
        assert_eq!(
            scope(quote! { impl<T: Fn() -> u8> crate::a::Card<T> where T: Copy {} }),
            "class_impl_Card"
        );
    }

    #[test]
    fn a_generated_macro_takes_and_passes_the_entrance() {
        let this = crate_name();
        assert_eq!(
            items(quote! {
                macro_rules! __elwindui_props_Card {
                    (@set $r:expr) => { $crate::__elwindui_props_Card!(@set_from $r); };
                    (@set_from $r:expr) => { $crate::w::__elwindui_shape_of_B::__elwindui_props_B!(@set $r) };
                    ($($t:tt)*) => {};
                }
            }),
            quote! {
                macro_rules! __elwindui_props_Card {
                    (@extern #this [$($__elwindui_root:tt)*] @$__elwindui_arm:ident $($__elwindui_rest:tt)*) => {
                        $($__elwindui_root)*::__elwindui_props_Card! {
                            @$__elwindui_arm [$($__elwindui_root)*] $($__elwindui_rest)*
                        }
                    };
                    (@extern $($__elwindui_other:ident [$($__elwindui_root:tt)*])? @$__elwindui_arm:ident $($__elwindui_rest:tt)*) => {
                        $crate::__elwindui_props_Card! { @$__elwindui_arm [$crate] $($__elwindui_rest)* }
                    };
                    (@set [$($__elwindui_root:tt)*] $r:expr) => {
                        $($__elwindui_root)*::__elwindui_props_Card!(@set_from [$($__elwindui_root)*] $r);
                    };
                    (@set_from [$($__elwindui_root:tt)*] $r:expr) => {
                        $($__elwindui_root)*::__elwindui_props_B!(@set [$($__elwindui_root)*] $r)
                    };
                    ($($t:tt)*) => {};
                }
            }
            .to_string()
        );
    }

    #[test]
    fn routing_is_done_once_and_leaves_authored_macros_alone() {
        let authored = quote! {
            fn f() { crate::set!(@set a); other::props!(@x); let s = "crate::__elwindui_props_A!(@x)"; }
        };
        assert_eq!(items(authored.clone()), authored.to_string());
        let once = route_items(
            quote! {
                crate::__elwindui_props_Base!(@set a);
                elwindui::core::__elwindui_props_Button!(@set a);
                other::__elwindui_shape_of_A::__elwindui_props_A!(@set b);
                other::__elwindui_ctor_A!(@new A);
            },
            "component_Card",
        );
        assert_eq!(
            route_items(once.clone(), "class_Card").to_string(),
            once.to_string()
        );
    }

    #[test]
    fn an_expression_keeps_its_entrance_in_a_block() {
        let routed = route_expression(quote! {{ crate::__elwindui_ctor_A!(@new A) }}).to_string();
        assert!(routed.starts_with("{ # [doc (hidden)]"), "{routed}");
        assert!(
            routed.ends_with(
                "{ __elwindui_root_expression :: __elwindui_ctor_A ! (@ new [__elwindui_root_expression] A) } }"
            ),
            "{routed}"
        );
        let plain = quote! { Foo::new() };
        assert_eq!(
            route_expression(plain.clone()).to_string(),
            plain.to_string()
        );
    }
}
