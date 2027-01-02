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
/// The modules that re-export a class's macros beside the class.
const CLASS_MODULE_PREFIXES: [&str; 2] = ["__elwindui_macros_of_", "__elwindui_shape_of_"];

/// The name of the macro parameter that holds the entrance.
pub fn entrance_parameter() -> Ident {
    Ident::new("__elwindui_root", Span::call_site())
}

/// How a generated macro takes the entrance.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    /// `(@name [entrance] ..)`: after the name, so that a wrong arm is rejected by its first token.
    Named,
    /// `([entrance] ..)`.
    Leading,
    /// The macro calls no other macro of its crate by path.
    None,
}

fn protocol(name: &str) -> Option<Protocol> {
    const PROTOCOLS: [(&str, Protocol); 7] = [
        ("__elwindui_props_", Protocol::Named),
        ("__elwindui_ctor_", Protocol::Named),
        ("__elwindui_template_capabilities_", Protocol::Named),
        ("__elwindui_inherit_", Protocol::Leading),
        ("__elwindui_check_not_sealed_", Protocol::None),
        ("__elwindui_apply_own_ext_", Protocol::None),
        ("__elwindui_continue_recursive_inherits_of_", Protocol::None),
    ];
    PROTOCOLS
        .iter()
        .find(|(prefix, _)| name.starts_with(prefix))
        .map(|(_, protocol)| *protocol)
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

struct Router {
    entrance: String,
    /// The span of the first same-crate call, once there is one.
    used: Option<Span>,
}

/// What a path before a generated macro's name leads to.
enum Route {
    /// This crate, from an expansion.
    Entrance(Span),
    /// The macro's own crate, from the body of an exported macro.
    Parameter,
    /// `elwindui::core`, the root of the crate that defines the framework's macros.
    Framework(Vec<TokenTree>),
    /// Another crate, by a path that need not be the defining crate's root.
    OtherCrate,
}

impl Router {
    fn new(scope: &str) -> Self {
        let scope = scope.replace("r#", "");
        Self {
            entrance: format!("{ENTRANCE_PREFIX}{scope}"),
            used: None,
        }
    }

    fn entrance_module(&self) -> Option<TokenStream> {
        let span = self.used?;
        let name = Ident::new(&self.entrance, span);
        let root = Ident::new("crate", span);
        Some(quote! {
            #[doc(hidden)]
            #[allow(unused_imports, non_snake_case)]
            mod #name {
                pub(crate) use #root::*;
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
            let Some(protocol) = protocol(&name.to_string()) else {
                out.push(token.clone());
                continue;
            };
            if is_macro_rules_bang(&out) {
                out.push(token.clone());
                if let Some(TokenTree::Group(arms)) = input.get(index) {
                    index += 1;
                    changed = true;
                    let body = self.stream(arms.stream()).unwrap_or(arms.stream());
                    out.push(regroup(arms, take_entrance(name, protocol, body)));
                }
                continue;
            }
            let Some((start, route)) = route_of(&out) else {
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
                Route::Framework(path) => {
                    let path: TokenStream = path.into_iter().collect();
                    Some(path)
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
            let passed = pass_entrance(protocol, entrance, inner);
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
fn route_of(before: &[TokenTree]) -> Option<(usize, Route)> {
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
    let in_class_module = CLASS_MODULE_PREFIXES
        .iter()
        .any(|prefix| last.to_string().starts_with(prefix));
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
    Some((start, Route::OtherCrate))
}

fn bracketed(tokens: TokenStream) -> TokenTree {
    Group::new(Delimiter::Bracket, tokens).into()
}

/// The arguments of a call, with the entrance in them. Without one, the called macro is another
/// crate's and finds its own.
fn pass_entrance(
    protocol: Protocol,
    entrance: Option<TokenStream>,
    arguments: TokenStream,
) -> TokenStream {
    // A generated item that is itself an attribute's input (`#[class]` on a generated struct) goes
    // through here once for each of the two expansions.
    let already = entrance.as_ref().is_some_and(|entrance| {
        let passed = bracketed(entrance.clone()).to_string();
        let at = if protocol == Protocol::Named { 2 } else { 0 };
        let argument = arguments.clone().into_iter().nth(at);
        argument.is_some_and(|argument| argument.to_string() == passed)
    }) || arguments.to_string().starts_with("@ extern")
        || arguments.to_string().starts_with("@extern");
    match (protocol, entrance) {
        _ if already => arguments,
        (Protocol::None, _) => arguments,
        (_, None) => quote! { @extern #arguments },
        (Protocol::Leading, Some(entrance)) => quote! { [#entrance] #arguments },
        (Protocol::Named, Some(entrance)) => after_name(arguments, bracketed(entrance)),
    }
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
fn take_entrance(name: &Ident, protocol: Protocol, arms: TokenStream) -> TokenStream {
    if protocol == Protocol::None {
        return arms;
    }
    let parameter = entrance_parameter();
    let pattern = || bracketed(quote! { $($#parameter:tt)* });
    let mut out = match protocol {
        // `$crate` is not denied here: only another crate calls these arms.
        Protocol::Named => quote! {
            (@extern @$__elwindui_arm:ident $($__elwindui_rest:tt)*) => {
                $crate::#name! { @$__elwindui_arm [$crate] $($__elwindui_rest)* }
            };
        },
        _ => quote! {
            (@extern $($__elwindui_rest:tt)*) => {
                $crate::#name! { [$crate] $($__elwindui_rest)* }
            };
        },
    };
    let mut matcher = true;
    for token in arms {
        match &token {
            TokenTree::Group(group) if matcher => {
                matcher = false;
                let routed = match protocol {
                    Protocol::Named => after_name(group.stream(), pattern()),
                    _ => {
                        let pattern = pattern();
                        let rest = group.stream();
                        quote! { #pattern #rest }
                    }
                };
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
                crate::a::private::__elwindui_macros_of_Base::__elwindui_inherit_Base!(Card; x);
                crate::a::private::__elwindui_macros_of_Base::__elwindui_apply_own_ext_Base!(k; []);
            }),
            with_entrance(quote! {
                __elwindui_root_component_Card::__elwindui_inherit_Base!(
                    [__elwindui_root_component_Card] Card; x
                );
                __elwindui_root_component_Card::__elwindui_apply_own_ext_Base!(k; []);
            })
        );
    }

    #[test]
    fn a_call_to_another_crate_passes_that_crate() {
        assert_eq!(
            items(quote! {
                elwindui::core::__elwindui_props_Button!(@set b, text, "x");
                ::other::__elwindui_ctor_Foo!(@new other::Foo, props = []);
                other::ui::__elwindui_shape_of_Foo::__elwindui_props_Foo!(@clear b, text);
                other::ui::__elwindui_macros_of_Foo::__elwindui_inherit_Foo!(Card; );
                other::ui::__elwindui_macros_of_Foo::__elwindui_check_not_sealed_Foo!();
            }),
            quote! {
                elwindui::core::__elwindui_props_Button!(@set [elwindui::core] b, text, "x");
                ::other::__elwindui_ctor_Foo!(@extern @new other::Foo, props = []);
                other::ui::__elwindui_shape_of_Foo::__elwindui_props_Foo!(@extern @clear b, text);
                other::ui::__elwindui_macros_of_Foo::__elwindui_inherit_Foo!(@extern Card; );
                other::ui::__elwindui_macros_of_Foo::__elwindui_check_not_sealed_Foo!();
            }
            .to_string()
        );
    }

    #[test]
    fn a_generated_macro_takes_and_passes_the_entrance() {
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
                    (@extern @$__elwindui_arm:ident $($__elwindui_rest:tt)*) => {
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
                other::__elwindui_macros_of_A::__elwindui_inherit_A!(B;);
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
