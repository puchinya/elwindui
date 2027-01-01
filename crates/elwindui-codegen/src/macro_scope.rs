//! The names that the arguments of a macro bind for themselves (Issue #466).
//!
//! Codegen replaces an owner path (`vm.name`) and the template parent's alias in the arguments of a
//! macro whose grammar it does not know. `assert!(rows.iter().all(|vm| vm.count == 9))` binds a `vm`
//! of its own there, so each bound name is renamed out of the way first and restored afterwards.

use proc_macro2::{Group, Ident, TokenStream, TokenTree};
use quote::{ToTokens, format_ident};
use syn::ext::IdentExt as _;
use syn::parse::{Parse as _, ParseStream, Parser as _};
use syn::visit_mut::{self, VisitMut};

const HIDDEN: &str = "__elwindui_bound_";

/// The arguments of `call`, with every name that they bind hidden wherever it is bound or read.
/// Arguments in which nothing is bound come back exactly as written.
pub(crate) fn hide_bound_names(call: &syn::Macro) -> TokenStream {
    hide(call, &[])
}

/// Undoes [`hide_bound_names`].
pub(crate) fn restore_bound_names(tokens: TokenStream) -> TokenStream {
    rename(tokens, &|ident| {
        let name = ident.to_string();
        Some(Ident::new(name.strip_prefix(HIDDEN)?, ident.span()))
    })
}

pub(crate) fn is_hidden(name: &str) -> bool {
    name.starts_with(HIDDEN)
}

fn hidden(ident: &Ident) -> Ident {
    let mut hidden = format_ident!("{HIDDEN}{ident}");
    hidden.set_span(ident.span());
    hidden
}

fn rename(tokens: TokenStream, new_name: &dyn Fn(&Ident) -> Option<Ident>) -> TokenStream {
    let rename_tree = |tree: TokenTree| match tree {
        TokenTree::Ident(ident) => new_name(&ident).unwrap_or(ident).into(),
        TokenTree::Group(group) => {
            let mut renamed = Group::new(group.delimiter(), rename(group.stream(), new_name));
            renamed.set_span(group.span());
            renamed.into()
        }
        other => other,
    };
    tokens.into_iter().map(rename_tree).collect()
}

enum Arguments {
    Expressions(syn::punctuated::Punctuated<syn::Expr, syn::Token![,]>),
    Statements(Vec<syn::Stmt>),
}

fn parse_arguments(tokens: &TokenStream) -> Option<Arguments> {
    syn::punctuated::Punctuated::parse_terminated
        .parse2(tokens.clone())
        .map(Arguments::Expressions)
        .or_else(|_| {
            syn::Block::parse_within
                .parse2(tokens.clone())
                .map(Arguments::Statements)
        })
        .ok()
}

fn hide(call: &syn::Macro, scope: &[String]) -> TokenStream {
    let mut hider = Hider {
        scope: scope.to_vec(),
        changed: false,
    };
    // `matches!(value, Some(name))` and `assert_matches!`: the pattern also reads as an expression.
    let last = call.path.segments.last();
    let matches = last.is_some_and(|name| {
        ["matches", "assert_matches", "debug_assert_matches"]
            .iter()
            .any(|known| name.ident == known)
    });
    let read_matches = |input: ParseStream<'_>| {
        let mut value: syn::Expr = input.parse()?;
        let comma: syn::Token![,] = input.parse()?;
        let header = Header::read(input)?;
        if !(input.is_empty() || input.peek(syn::Token![,])) {
            return Err(input.error("not a pattern"));
        }
        hider.visit_expr_mut(&mut value);
        let mut tokens = value.to_token_stream();
        comma.to_tokens(&mut tokens);
        hider.scoped(|hider| hider.header(header, input, &mut tokens));
        tokens.extend(hider.own_grammar(input));
        Ok(tokens)
    };
    let tokens = match matches.then(|| read_matches.parse2(call.tokens.clone())) {
        Some(Ok(tokens)) => tokens,
        _ => hider.arguments(parse_arguments(&call.tokens), &call.tokens),
    };
    if hider.changed {
        tokens
    } else {
        call.tokens.clone()
    }
}

/// What may bind names in front of a `=>`, or stand as a pattern with a guard:
/// `pattern`, `pattern if guard`, `pattern = value` and `pattern = value, if guard`.
struct Header {
    pattern: syn::Pat,
    value: Option<(syn::Token![=], syn::Expr)>,
    comma: Option<syn::Token![,]>,
    guard: Option<(syn::Token![if], syn::Expr)>,
}

impl Header {
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        let pattern = syn::Pat::parse_multi_with_leading_vert(input)?;
        let value = if input.peek(syn::Token![=]) && !input.peek(syn::Token![=>]) {
            Some((input.parse()?, input.parse()?))
        } else {
            None
        };
        let comma = if input.peek(syn::Token![,]) && input.peek2(syn::Token![if]) {
            Some(input.parse()?)
        } else {
            None
        };
        let guard = match input.parse::<Option<syn::Token![if]>>()? {
            Some(token) => Some((token, input.parse()?)),
            None => None,
        };
        Ok(Self {
            pattern,
            value,
            comma,
            guard,
        })
    }

    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let header = Self::read(input)?;
        let guarded = header.guard.is_some() && header.comma.is_none();
        let ends = input.is_empty() || input.peek(syn::Token![,]) || input.peek(syn::Token![;]);
        if (input.peek(syn::Token![=>]) || guarded && ends) && binds(&header.pattern) {
            Ok(header)
        } else {
            Err(input.error("not a pattern"))
        }
    }
}

/// Whether `pattern` binds a name, and is not a call or a macro that also reads as a pattern
/// (`key(vm) => ..`).
fn binds(pattern: &syn::Pat) -> bool {
    #[derive(Default)]
    struct Binds {
        name: bool,
        expression: bool,
    }
    impl<'ast> syn::visit::Visit<'ast> for Binds {
        fn visit_pat_ident(&mut self, pattern: &'ast syn::PatIdent) {
            self.name |= !pattern.ident.to_string().starts_with(char::is_uppercase);
            syn::visit::visit_pat_ident(self, pattern);
        }
        fn visit_pat_tuple_struct(&mut self, pattern: &'ast syn::PatTupleStruct) {
            let callee = pattern.path.segments.last();
            self.expression |=
                callee.is_some_and(|name| !name.ident.to_string().starts_with(char::is_uppercase));
            syn::visit::visit_pat_tuple_struct(self, pattern);
        }
        fn visit_macro(&mut self, _: &'ast syn::Macro) {
            self.expression = true;
        }
    }
    let mut found = Binds::default();
    syn::visit::Visit::visit_pat(&mut found, pattern);
    found.name && !found.expression
}

/// Parses a `T` at the front of `input`, and consumes nothing if there is none.
fn take<T>(
    input: ParseStream<'_>,
    parse: impl FnOnce(ParseStream<'_>) -> syn::Result<T>,
) -> Option<T> {
    use syn::parse::discouraged::Speculative as _;
    let fork = input.fork();
    let parsed = parse(&fork).ok()?;
    input.advance_to(&fork);
    Some(parsed)
}

/// An item with a body of its own. A macro call also parses as an item.
fn parse_item(input: ParseStream<'_>) -> syn::Result<syn::Item> {
    match input.parse()? {
        syn::Item::Verbatim(_) => Err(input.error("not an item")),
        syn::Item::Macro(call) if call.ident.is_none() => Err(input.error("not an item")),
        item => Ok(item),
    }
}

/// Hides every name that is not a field, a method or a part of a longer path.
fn hide_values(tokens: TokenStream) -> TokenStream {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let punct = |at: Option<usize>, ch: char| {
        let tree = at.and_then(|at| trees.get(at));
        matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == ch)
    };
    let hide_tree = |index: usize| match &trees[index] {
        TokenTree::Ident(ident) => {
            let (before, next) = (index.checked_sub(1), Some(index + 1));
            let field = punct(before, '.') && !punct(index.checked_sub(2), '.');
            let segment = punct(before, ':') && punct(index.checked_sub(2), ':')
                || punct(next, ':') && punct(Some(index + 2), ':');
            let name = ident.to_string();
            let value = syn::parse_str::<Ident>(&name).is_ok() && !name.starts_with("r#");
            if field || segment || !value {
                ident.clone().into()
            } else {
                hidden(ident).into()
            }
        }
        TokenTree::Group(group) => {
            let mut inner = Group::new(group.delimiter(), hide_values(group.stream()));
            inner.set_span(group.span());
            inner.into()
        }
        other => other.clone(),
    };
    (0..trees.len()).map(hide_tree).collect()
}

struct Hider {
    scope: Vec<String>,
    changed: bool,
}

impl Hider {
    /// `parsed` is what `tokens` were read as, if they are plain Rust.
    fn arguments(&mut self, parsed: Option<Arguments>, tokens: &TokenStream) -> TokenStream {
        match parsed {
            Some(Arguments::Expressions(mut expressions)) => {
                for expression in expressions.iter_mut() {
                    self.visit_expr_mut(expression);
                }
                expressions.to_token_stream()
            }
            Some(Arguments::Statements(mut statements)) => {
                for statement in statements.iter_mut() {
                    self.visit_stmt_mut(statement);
                }
                statements.iter().map(ToTokens::to_token_stream).collect()
            }
            None => {
                let grammar = |input: ParseStream<'_>| Ok(self.own_grammar(input));
                grammar
                    .parse2(tokens.clone())
                    .unwrap_or_else(|_| tokens.clone())
            }
        }
    }

    /// Arguments in a grammar of their own: every part that reads as Rust is taken as such, from
    /// the front, and every other token stays. A pattern in front of a `=>` binds its names up to
    /// the next `,` or `;`.
    fn own_grammar(&mut self, input: ParseStream<'_>) -> TokenStream {
        let mut tokens = TokenStream::new();
        while !input.is_empty() {
            self.part(input, &mut tokens);
        }
        tokens
    }

    fn part(&mut self, input: ParseStream<'_>, tokens: &mut TokenStream) {
        if let Some(header) = take(input, Header::parse) {
            self.scoped(|this| this.header(header, input, tokens));
        } else if let Some(mut item) = take(input, parse_item) {
            self.visit_item_mut(&mut item);
            item.to_tokens(tokens);
        } else if let Some(mut expression) = take(input, syn::Expr::parse) {
            self.visit_expr_mut(&mut expression);
            expression.to_tokens(tokens);
        } else if let Ok(tree) = input.parse::<TokenTree>() {
            self.token(tree, input, tokens);
        }
    }

    fn header(&mut self, header: Header, input: ParseStream<'_>, tokens: &mut TokenStream) {
        let Header {
            mut pattern,
            mut value,
            comma,
            mut guard,
        } = header;
        if let Some((_, value)) = &mut value {
            self.visit_expr_mut(value);
        }
        self.visit_pat_mut(&mut pattern);
        pattern.to_tokens(tokens);
        if let Some((equals, value)) = value {
            equals.to_tokens(tokens);
            value.to_tokens(tokens);
        }
        comma.to_tokens(tokens);
        if let Some((token, guard)) = &mut guard {
            self.visit_expr_mut(guard);
            token.to_tokens(tokens);
            guard.to_tokens(tokens);
        }
        let Some(arrow) = take(input, |input| input.parse::<syn::Token![=>]>()) else {
            return;
        };
        arrow.to_tokens(tokens);
        // The names reach up to the separator, or up to the next arm after a block.
        let arm = |input: ParseStream<'_>| {
            let ahead = input.fork();
            Header::read(&ahead).is_ok() && ahead.peek(syn::Token![=>])
        };
        let mut first = true;
        while !(input.is_empty() || input.peek(syn::Token![,]) || input.peek(syn::Token![;]))
            && (first || !arm(input))
        {
            first = false;
            self.part(input, tokens);
        }
    }

    /// A token that no Rust starts with here.
    fn token(&mut self, tree: TokenTree, input: ParseStream<'_>, tokens: &mut TokenStream) {
        match tree {
            TokenTree::Group(group) => {
                let inner = self.scoped(|this| {
                    this.arguments(parse_arguments(&group.stream()), &group.stream())
                });
                let mut rebuilt = Group::new(group.delimiter(), inner);
                rebuilt.set_span(group.span());
                tokens.extend([TokenTree::Group(rebuilt)]);
            }
            // `$name` is a fragment of a macro definition.
            TokenTree::Punct(punct) if punct.as_char() == '$' => {
                tokens.extend([TokenTree::Punct(punct)]);
                if let Some(ident) = take(input, syn::Ident::parse_any) {
                    let raw = ident.to_string().starts_with("r#");
                    self.changed |= !raw;
                    tokens.extend([if raw { ident } else { hidden(&ident) }]);
                }
            }
            TokenTree::Ident(mut word) => {
                let binds = word == "let" || word == "for";
                self.hide(&mut word);
                tokens.extend([word]);
                if binds && let Some(mut pattern) = take(input, syn::Pat::parse_single) {
                    self.visit_pat_mut(&mut pattern);
                    pattern.to_tokens(tokens);
                }
            }
            other => tokens.extend([other]),
        }
    }

    fn scoped<T>(&mut self, visit: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.scope.len();
        let result = visit(self);
        self.scope.truncate(outer);
        result
    }

    fn hide(&mut self, ident: &mut Ident) {
        if self.scope.iter().any(|name| ident == name) {
            *ident = hidden(ident);
            self.changed = true;
        }
    }
}

impl VisitMut for Hider {
    fn visit_expr_path_mut(&mut self, expression: &mut syn::ExprPath) {
        if expression.qself.is_none() && expression.path.get_ident().is_some() {
            self.hide(&mut expression.path.segments[0].ident);
        }
    }

    /// Binds the names of a pattern for the rest of the scope.
    fn visit_pat_ident_mut(&mut self, pattern: &mut syn::PatIdent) {
        // `None` or an imported variant parses as a binding, and a raw name cannot be renamed.
        let name = pattern.ident.to_string();
        if !name.starts_with(char::is_uppercase) && !name.starts_with("r#") {
            self.scope.push(name);
            self.hide(&mut pattern.ident);
        }
        if let Some((_, inner)) = &mut pattern.subpat {
            self.visit_pat_mut(inner);
        }
    }

    fn visit_field_value_mut(&mut self, field: &mut syn::FieldValue) {
        if field.colon_token.is_none() {
            if let syn::Member::Named(name) = &mut field.member {
                self.hide(name);
            }
            return;
        }
        self.visit_expr_mut(&mut field.expr);
    }

    fn visit_macro_mut(&mut self, call: &mut syn::Macro) {
        let tokens = hide(call, &self.scope);
        if tokens.to_string() != call.tokens.to_string() {
            self.changed = true;
            call.tokens = tokens;
        }
    }

    /// An item reads nothing from the view around it, so every value in it is its own. A store
    /// (`Store::instance()`) is not a value of the view.
    fn visit_item_mut(&mut self, item: &mut syn::Item) {
        *item = syn::Item::Verbatim(hide_values(item.to_token_stream()));
        self.changed = true;
    }

    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        self.scoped(|this| visit_mut::visit_block_mut(this, block));
    }

    fn visit_local_mut(&mut self, local: &mut syn::Local) {
        if let Some(init) = &mut local.init {
            self.visit_expr_mut(&mut init.expr);
            if let Some((_, diverge)) = &mut init.diverge {
                self.visit_expr_mut(diverge);
            }
        }
        self.visit_pat_mut(&mut local.pat);
    }

    fn visit_expr_let_mut(&mut self, expression: &mut syn::ExprLet) {
        self.visit_expr_mut(&mut expression.expr);
        self.visit_pat_mut(&mut expression.pat);
    }

    fn visit_expr_if_mut(&mut self, expression: &mut syn::ExprIf) {
        self.scoped(|this| {
            this.visit_expr_mut(&mut expression.cond);
            this.visit_block_mut(&mut expression.then_branch);
        });
        if let Some((_, otherwise)) = &mut expression.else_branch {
            self.visit_expr_mut(otherwise);
        }
    }

    fn visit_expr_while_mut(&mut self, expression: &mut syn::ExprWhile) {
        self.scoped(|this| {
            this.visit_expr_mut(&mut expression.cond);
            this.visit_block_mut(&mut expression.body);
        });
    }

    fn visit_expr_for_loop_mut(&mut self, expression: &mut syn::ExprForLoop) {
        self.visit_expr_mut(&mut expression.expr);
        self.scoped(|this| {
            this.visit_pat_mut(&mut expression.pat);
            this.visit_block_mut(&mut expression.body);
        });
    }

    fn visit_expr_closure_mut(&mut self, expression: &mut syn::ExprClosure) {
        self.scoped(|this| {
            for input in expression.inputs.iter_mut() {
                this.visit_pat_mut(input);
            }
            this.visit_expr_mut(&mut expression.body);
        });
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        self.scoped(|this| {
            this.visit_pat_mut(&mut arm.pat);
            if let Some((_, guard)) = &mut arm.guard {
                this.visit_expr_mut(guard);
            }
            this.visit_expr_mut(&mut arm.body);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arguments of `m!(source)` after replacing what is left of `vm`.
    fn rewritten(name: &str, source: &str) -> String {
        let call: syn::Macro = syn::parse_str(&format!("{name}!({source})")).unwrap();
        let tokens = rename(hide_bound_names(&call), &|ident| {
            (ident == "vm").then(|| Ident::new("FREE", ident.span()))
        });
        restore_bound_names(tokens).to_string()
    }

    fn check(name: &str, source: &str, expected: &str) {
        let expected: TokenStream = syn::parse_str(expected).unwrap();
        // Only the spacing of a token stream differs between a parsed part and the source.
        let text = |tokens: String| tokens.replace(' ', "");
        assert_eq!(text(rewritten(name, source)), text(expected.to_string()));
    }

    #[test]
    fn only_a_name_that_the_arguments_do_not_bind_is_free() {
        check("m", "vm.a, 1", "FREE.a, 1");
        check(
            "m",
            "l.all(|vm| vm.a == 9), vm.a",
            "l.all(|vm| vm.a == 9), FREE.a",
        );
        check(
            "m",
            "{ let vm = f(vm); vm.a }",
            "{ let vm = f(FREE); vm.a }",
        );
        check(
            "m",
            "match vm { Some(vm) if vm.a => vm.b, None => vm.c }",
            "match FREE { Some(vm) if vm.a => vm.b, None => FREE.c }",
        );
        check(
            "m",
            "if let Some(vm) = vm { vm } else { vm }",
            "if let Some(vm) = FREE { vm } else { FREE }",
        );
        check(
            "m",
            "{ for vm in vm { vm.a; } vm }",
            "{ for vm in FREE { vm.a; } FREE }",
        );
        check(
            "m",
            "|vm| S { vm }, |vm| n!(vm.a), n!(vm.a)",
            "|vm| S { vm }, |vm| n!(vm.a), n!(FREE.a)",
        );
        check("m", "let vm = 1; vm + 1", "let vm = 1; vm + 1");
        check(
            "m",
            "{ fn f(vm: &T) { vm.a } vm.a }",
            "{ fn f(vm: &T) { vm.a } FREE.a }",
        );
        check(
            "matches",
            "vm.a, Some(vm) if vm > 1",
            "FREE.a, Some(vm) if vm > 1",
        );
    }

    #[test]
    fn a_grammar_of_its_own_keeps_the_names_it_binds() {
        check("m", "vm => vm + 1", "vm => vm + 1");
        check("m", "Some(vm) => vm.a; x", "Some(vm) => vm.a; x");
        check("m", "$vm.a ; vm.a", "$vm.a ; FREE.a");
        check("m", "x => vm.a", "x => FREE.a");
        check(
            "m",
            "1 => r.fold(0, |a, vm| a + vm.c), 2 => vm.c",
            "1 => r.fold(0, |a, vm| a + vm.c), 2 => FREE.c",
        );
        check(
            "m",
            "1 => |a, vm| a + vm.c, 2 => vm.c",
            "1 => |a, vm| a + vm.c, 2 => FREE.c",
        );
        check(
            "m",
            "r.first(), Some(vm) if vm.c == 9, vm.c",
            "r.first(), Some(vm) if vm.c == 9, FREE.c",
        );
        check(
            "m",
            "1 => { let (a, vm) = (1, p(vm)); vm.c }, 2 => vm.c",
            "1 => { let (a, vm) = (1, p(FREE)); vm.c }, 2 => FREE.c",
        );
        check(
            "m",
            "r => r.map(|&P { c: ref vm, .. }| *vm), vm => 1, 2 => vm",
            "r => r.map(|&P { c: ref vm, .. }| *vm), vm => 1, 2 => FREE",
        );
        check(
            "m",
            "vm = vm.next(), if vm.ok => vm.a, x = vm.b => vm.c",
            "vm = FREE.next(), if vm.ok => vm.a, x = FREE.b => FREE.c",
        );
        check(
            "m",
            "Some(vm) => { vm.a } None => { vm.b }",
            "Some(vm) => { vm.a } None => { FREE.b }",
        );
        check("m", "vm => %vm.a, %vm.b", "vm => %vm.a, %FREE.b");
        check(
            "m",
            "1 => 2, fn f(vm: &T) { vm.a }",
            "1 => 2, fn f(vm: &T) { vm.a }",
        );
        check("m", "for vm in r => vm.a", "for vm in r => vm.a");
        check(
            "m",
            "vm => vm.a => vm.b, vm.c",
            "vm => vm.a => vm.b, FREE.c",
        );
        check(
            "m",
            "vm => { vm.a } else vm.b; vm.c",
            "vm => { vm.a } else vm.b; FREE.c",
        );
        check("matches", "vm.a, vm", "FREE.a, vm");
        check("regex_matches", "vm.a, vm.b", "FREE.a, FREE.b");
        check(
            "matches",
            "vm.a, Some(vm) | Ok(vm)",
            "FREE.a, Some(vm) | Ok(vm)",
        );
        check(
            "assert_matches",
            "vm.a, Some(vm), \"{}\", vm.b",
            "FREE.a, Some(vm), \"{}\", FREE.b",
        );
    }

    #[test]
    fn a_grammar_of_its_own_reads_the_names_it_does_not_bind() {
        check("m", "1 => vm.a || vm.b > 0", "1 => FREE.a || FREE.b > 0");
        check(
            "m",
            "1 => vm.a | vm.b, 2 => 1 | vm.c",
            "1 => FREE.a | FREE.b, 2 => 1 | FREE.c",
        );
        check(
            "m",
            "f(vm.a) => vm.b, f(vm) => vm.c",
            "f(FREE.a) => FREE.b, f(FREE) => FREE.c",
        );
        check(
            "m",
            "format!(\"{}\", vm.a) => vm.b",
            "format!(\"{}\", FREE.a) => FREE.b",
        );
        check("m", "1 => &mut vm.a", "1 => &mut FREE.a");
        check(
            "m",
            "{ \"k\": vm.a, \"r\": r.map(|vm| vm.a) }",
            "{ \"k\": FREE.a, \"r\": r.map(|vm| vm.a) }",
        );
    }
}
