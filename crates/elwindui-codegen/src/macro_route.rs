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
//! brackets and the body calls itself and the other macros of its crate through it. A caller in
//! another crate puts `@extern` first instead, and the macro passes its own `$crate`, which is not
//! denied there. That costs one more expansion, so the many calls to the framework's own macros
//! (`elwindui::core::..`, always the defining crate's root) pass the path itself.
//!
//! The generators write `crate::__elwindui_..!(..)` and `$crate::__elwindui_..!(..)` and know
//! nothing of this; [`route_items`] and [`route_expression`] rewrite the finished expansion once.

use proc_macro2::{Delimiter, Group, Ident, Spacing, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote};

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

/// What tells this crate from another in an exported macro: see [`Route::Ambiguous`].
fn crate_name() -> Ident {
    let name = crate::component_frontend::compiling_crate_key().replace('-', "_");
    Ident::new(&format!("__elwindui_crate_{name}"), Span::call_site())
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

/// Re-exports the class itself in its own module, exactly as visible as `visibility` makes it
/// beside that module.
pub fn concrete_alias(class_name: &syn::Ident, visibility: &syn::Visibility) -> TokenStream {
    let alias = concrete_alias_ident();
    let visibility = match visibility {
        syn::Visibility::Public(_) => quote! { pub },
        syn::Visibility::Inherited => quote! { pub(super) },
        syn::Visibility::Restricted(restricted) => {
            let path = &restricted.path;
            let first = path.segments.first().map(|segment| segment.ident.clone());
            match first {
                Some(first) if first == "crate" => quote! { pub(in #path) },
                Some(first) if first == "super" => quote! { pub(in super::#path) },
                _ => quote! { pub(super) },
            }
        }
    };
    quote! { #visibility use super::#class_name as #alias; }
}

/// In a class's own module: the same module of the class it inherits, at `path`. A `path` that
/// starts with a name imported beside the class (`use some_crate as external;`) needs that scope.
pub fn parent_module(path: &TokenStream) -> TokenStream {
    let name = parent_module_ident();
    let in_crate = matches!(
        path.clone().into_iter().next(),
        Some(TokenTree::Ident(first)) if first == "crate"
    );
    if in_crate {
        return quote! { pub use #path as #name; };
    }
    quote! {
        mod __elwindui_scope {
            #[allow(unused_imports)]
            use super::super::*;
            pub use #path as #name;
        }
        pub use __elwindui_scope::#name;
    }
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
    /// The entrances to crates that may be this one under another name: module, path, span.
    aliases: Vec<(Ident, TokenStream)>,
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
    /// Another crate, by a path that need not be the defining crate's root.
    OtherCrate,
    /// The same, while this crate has a type of that name too: `extern crate self as me;` makes
    /// `me::Foo` this crate's own. Only the called macro can tell, by the crate name it was
    /// generated with.
    Ambiguous(Vec<TokenTree>),
}

impl Router {
    fn new(scope: &str) -> Self {
        let scope = scope.replace("r#", "");
        Self {
            entrance: format!("{ENTRANCE_PREFIX}{scope}"),
            used: None,
            aliases: Vec::new(),
        }
    }

    fn entrance_module(&self) -> Option<TokenStream> {
        let own = self.used.map(|span| {
            let root = Ident::new("crate", span);
            let imports = quote! { pub(crate) use #root::*; };
            (Ident::new(&self.entrance, span), imports)
        });
        let aliases = self.aliases.iter().map(|(name, root)| {
            // The name may be an import of the module that the expansion is in.
            let imports = quote! {
                mod __elwindui_scope {
                    pub(super) use super::super::*;
                    pub(super) use #root as __elwindui_crate;
                }
                pub(crate) use __elwindui_scope::__elwindui_crate::*;
            };
            (name.clone(), imports)
        });
        let modules: Vec<_> = own
            .into_iter()
            .chain(aliases)
            .map(|(name, imports)| {
                quote! {
                    #[doc(hidden)]
                    #[allow(unused_imports, non_snake_case)]
                    mod #name {
                        #imports
                    }
                }
            })
            .collect();
        (!modules.is_empty()).then(|| modules.into_iter().collect())
    }

    /// The entrance to the crate that `path` names.
    fn alias(&mut self, path: Vec<TokenTree>) -> Ident {
        let root: TokenStream = path.into_iter().collect();
        let suffix: String = root
            .to_string()
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let name = Ident::new(&format!("{}_as_{suffix}", self.entrance), Span::call_site());
        if !self.aliases.iter().any(|(known, _)| *known == name) {
            self.aliases.push((name.clone(), root));
        }
        name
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
            let Some((start, route)) = route_of(&out, &text) else {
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
                Route::OtherCrate => None,
                Route::Ambiguous(path) if arguments.is_some() => {
                    let alias = self.alias(path);
                    let this = crate_name();
                    out.truncate(start);
                    out.extend(quote! { #alias:: });
                    first = Some(TokenTree::Group(Group::new(
                        Delimiter::None,
                        quote! { @extern #this [#alias] },
                    )));
                    None
                }
                Route::Ambiguous(_) => None,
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
                    (Some(entrance), _) => pass_entrance(entrance, inner),
                    (None, Some(TokenTree::Group(group)))
                        if group.delimiter() == Delimiter::None =>
                    {
                        let external = group.stream();
                        quote! { #external #inner }
                    }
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
fn route_of(before: &[TokenTree], name: &str) -> Option<(usize, Route)> {
    let mut start = before.len();
    let mut names: Vec<&Ident> = Vec::new();
    while start >= 2 && is_punct(before.get(start - 1), ':') && is_punct(before.get(start - 2), ':')
    {
        let Some(TokenTree::Ident(name)) = start.checked_sub(3).and_then(|at| before.get(at))
        else {
            break;
        };
        names.push(name);
        start -= 3;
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
    let same_crate =
        |name| type_of_macro(name).is_some_and(crate::component_frontend::is_same_crate_type);
    if names.len() == 1 && same_crate(name) {
        let path = before[start..before.len() - 2].to_vec();
        return Some((start, Route::Ambiguous(path)));
    }
    Some((start, Route::OtherCrate))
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
    fn a_crate_that_may_be_this_one_is_reached_through_its_own_entrance() {
        crate::component_frontend::register_class_backed_constructor("RoutedByAlias");
        let this = crate_name();
        assert_eq!(
            items(quote! { me::__elwindui_ctor_RoutedByAlias!(@new me::RoutedByAlias); }),
            quote! {
                __elwindui_root_component_Card_as_me::__elwindui_ctor_RoutedByAlias!(
                    @extern #this [__elwindui_root_component_Card_as_me] @new me::RoutedByAlias
                );
                #[doc(hidden)]
                #[allow(unused_imports, non_snake_case)]
                mod __elwindui_root_component_Card_as_me {
                    mod __elwindui_scope {
                        pub(super) use super::super::*;
                        pub(super) use me as __elwindui_crate;
                    }
                    pub(crate) use __elwindui_scope::__elwindui_crate::*;
                }
            }
            .to_string()
        );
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
