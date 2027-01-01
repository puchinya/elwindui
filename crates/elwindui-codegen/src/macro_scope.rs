//! The names that the arguments of a macro bind for themselves (Issue #466).
//!
//! Codegen replaces an owner path (`vm.name`) and the template parent's alias in the arguments of a
//! macro whose grammar it does not know. `assert!(rows.iter().all(|vm| vm.count == 9))` binds a `vm`
//! of its own there, so each bound name is renamed out of the way first and restored afterwards.

use proc_macro2::{Delimiter, Group, Ident, TokenStream, TokenTree};
use quote::{ToTokens, format_ident};
use syn::parse::{ParseStream, Parser as _};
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
    /// `matches!(value, pattern if guard)`
    Matches(Box<syn::Expr>, syn::Token![,], Box<MatchesPattern>),
}

struct MatchesPattern {
    pattern: syn::Pat,
    guard: Option<(syn::Token![if], syn::Expr)>,
    comma: Option<syn::Token![,]>,
}

fn parse(call: &syn::Macro) -> Option<Arguments> {
    let tokens = || call.tokens.clone();
    let last = call.path.segments.last();
    if last.is_some_and(|name| name.ident == "matches") {
        let matches = |input: ParseStream<'_>| {
            let value = input.parse()?;
            let comma = input.parse()?;
            let pattern = syn::Pat::parse_multi_with_leading_vert(input)?;
            let guard = match input.parse::<Option<syn::Token![if]>>()? {
                Some(token) => Some((token, input.parse()?)),
                None => None,
            };
            let pattern = MatchesPattern {
                pattern,
                guard,
                comma: input.parse()?,
            };
            Ok(Arguments::Matches(value, comma, Box::new(pattern)))
        };
        return matches.parse2(tokens()).ok();
    }
    syn::punctuated::Punctuated::parse_terminated
        .parse2(tokens())
        .map(Arguments::Expressions)
        .or_else(|_| {
            syn::Block::parse_within
                .parse2(tokens())
                .map(Arguments::Statements)
        })
        .ok()
}

fn hide(call: &syn::Macro, scope: &[String]) -> TokenStream {
    let mut hider = Hider {
        scope: scope.to_vec(),
        changed: false,
    };
    let Some(mut arguments) = parse(call) else {
        let mut names = scope.to_vec();
        collect_binders(&call.tokens, &mut names);
        names.retain(|name| !name.starts_with("r#"));
        return rename(call.tokens.clone(), &|ident| {
            names
                .iter()
                .any(|name| ident == name)
                .then(|| hidden(ident))
        });
    };
    let tokens = match &mut arguments {
        Arguments::Expressions(expressions) => {
            for expression in expressions.iter_mut() {
                hider.visit_expr_mut(expression);
            }
            expressions.to_token_stream()
        }
        Arguments::Statements(statements) => {
            for statement in statements.iter_mut() {
                hider.visit_stmt_mut(statement);
            }
            statements.iter().map(ToTokens::to_token_stream).collect()
        }
        Arguments::Matches(value, comma, rest) => {
            hider.visit_expr_mut(value);
            hider.visit_pat_mut(&mut rest.pattern);
            let mut tokens = value.to_token_stream();
            comma.to_tokens(&mut tokens);
            rest.pattern.to_tokens(&mut tokens);
            if let Some((token, guard)) = &mut rest.guard {
                hider.visit_expr_mut(guard);
                token.to_tokens(&mut tokens);
                guard.to_tokens(&mut tokens);
            }
            rest.comma.to_tokens(&mut tokens);
            tokens
        }
    };
    if hider.changed {
        tokens
    } else {
        call.tokens.clone()
    }
}

/// The names that arguments in a grammar of their own appear to bind: `$name`, `name => ..`,
/// `let name`, `for name` and `|name|`. Codegen leaves such a name alone in the whole call.
fn collect_binders(tokens: &TokenStream, names: &mut Vec<String>) {
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let punct = |at: Option<usize>, ch: char| {
        let tree = at.and_then(|at| trees.get(at));
        matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == ch)
    };
    for (index, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Ident(ident) => {
                let before = index.checked_sub(1);
                let keyword = before.and_then(|at| trees.get(at)).is_some_and(
                    |tree| matches!(tree, TokenTree::Ident(word) if word == "let" || word == "for" || word == "mut"),
                );
                let arrow = punct(Some(index + 1), '=') && punct(Some(index + 2), '>');
                if keyword || arrow || punct(before, '$') || punct(before, '|') {
                    names.push(ident.to_string());
                }
            }
            TokenTree::Group(group) => {
                let arrow = punct(Some(index + 1), '=') && punct(Some(index + 2), '>');
                if arrow && group.delimiter() != Delimiter::Brace {
                    // `Some(name) => ..`
                    names.extend(group.stream().into_iter().filter_map(|tree| match tree {
                        TokenTree::Ident(ident) => Some(ident.to_string()),
                        _ => None,
                    }));
                }
                collect_binders(&group.stream(), names);
            }
            _ => {}
        }
    }
}

struct Hider {
    scope: Vec<String>,
    changed: bool,
}

impl Hider {
    fn scoped(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = self.scope.len();
        visit(self);
        self.scope.truncate(outer);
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

    /// An item reads nothing from around it, so nothing in it is for codegen.
    fn visit_item_mut(&mut self, item: &mut syn::Item) {
        let tokens = rename(item.to_token_stream(), &|ident| {
            let name = ident.to_string();
            syn::parse_str::<Ident>(&name).ok()?;
            (!name.starts_with("r#")).then(|| hidden(ident))
        });
        *item = syn::Item::Verbatim(tokens);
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
        assert_eq!(rewritten(name, source), expected.to_string());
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
        check("m", "$vm.a ; vm", "$vm.a ; vm");
        check("m", "x => vm.a", "x => FREE.a");
    }
}
