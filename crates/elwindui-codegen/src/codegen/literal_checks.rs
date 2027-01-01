//! Issue #468: the literals of a view that can be judged while compiling.
//!
//! A string given to a color or brush property must be `#RRGGBB` or `#RRGGBBAA`, and one that is
//! not is reported at the string itself. A literal that breaks the constraints of a property is
//! reported with the names of both.
//!
//! Only the class that declares a property knows its type, so the props macro decides
//! (`@if_color`). The source text of a component reaches the `impl` expansion without its
//! positions; the `struct` expansion keeps them in `literal_span_macro`, as `accessor_span_macro`
//! does for names.

use super::*;
use crate::ast::LetBinding;
use std::collections::BTreeMap;

fn literal_span_macro_ident(component: &str) -> syn::Ident {
    format_ident!("__elwindui_literal_span_{}", component)
}

/// The string literals in `tokens` that are no colors, with their positions.
fn malformed_literals(tokens: TokenStream, out: &mut BTreeMap<String, proc_macro2::Span>) {
    for tree in tokens {
        match tree {
            proc_macro2::TokenTree::Group(group) => malformed_literals(group.stream(), out),
            proc_macro2::TokenTree::Literal(literal) => {
                let text = literal.to_string();
                if let Ok(value) = syn::parse_str::<syn::LitStr>(&text)
                    && parse_hex_color_literal(&value.value()).is_err()
                {
                    out.entry(text).or_insert(literal.span());
                }
            }
            _ => {}
        }
    }
}

/// A macro of the component's `struct` expansion that reports an error at the position of one of
/// the strings in its `view!`.
pub(crate) fn literal_span_macro(item_struct: &syn::ItemStruct) -> TokenStream {
    let mut literals = BTreeMap::new();
    for field in &item_struct.fields {
        if let syn::Type::Macro(view) = &field.ty {
            malformed_literals(view.mac.tokens.clone(), &mut literals);
        }
    }
    if literals.is_empty() {
        return TokenStream::new();
    }
    let arms = literals.iter().map(|(text, span)| {
        let text: proc_macro2::Literal = text.parse().expect("it was a literal");
        quote::quote_spanned! {*span=>
            (#text, $message:literal) => { compile_error!($message); };
        }
    });
    let name = literal_span_macro_ident(&item_struct.ident.to_string());
    quote! {
        #[doc(hidden)]
        #[allow(unused_macros)]
        macro_rules! #name { #(#arms)* }
    }
}

/// The values that `value` can evaluate to: itself, or those of its branches.
pub(crate) fn result_values<'a>(
    value: &'a syn::Expr,
    out: &mut Vec<std::borrow::Cow<'a, syn::Expr>>,
) {
    use std::borrow::Cow;
    fn tail<'a>(block: &'a syn::Block, out: &mut Vec<Cow<'a, syn::Expr>>) {
        if let Some(syn::Stmt::Expr(value, None)) = block.stmts.last() {
            result_values(value, out);
        }
    }
    let converts = |call: &syn::ExprMethodCall| {
        call.args.is_empty()
            && ["into", "to_string", "to_owned"]
                .iter()
                .any(|name| call.method == name)
    };
    match value {
        syn::Expr::Paren(paren) => result_values(&paren.expr, out),
        syn::Expr::Group(group) => result_values(&group.expr, out),
        syn::Expr::Block(block) => tail(&block.block, out),
        syn::Expr::If(branch) => {
            tail(&branch.then_branch, out);
            if let Some((_, otherwise)) = &branch.else_branch {
                result_values(otherwise, out);
            }
        }
        syn::Expr::Match(choice) => {
            for arm in &choice.arms {
                result_values(&arm.body, out);
            }
        }
        syn::Expr::MethodCall(call) if converts(call) => result_values(&call.receiver, out),
        syn::Expr::Call(call) if matches!(&*call.func, syn::Expr::Path(path) if path.path.is_ident("Some")) => {
            for argument in &call.args {
                result_values(argument, out);
            }
        }
        syn::Expr::Macro(once) if once.mac.path.is_ident("once") => {
            if let Ok(inner) = once.mac.parse_body::<syn::Expr>() {
                let mut values = Vec::new();
                result_values(&inner, &mut values);
                out.extend(
                    values
                        .into_iter()
                        .map(|value| Cow::Owned(value.into_owned())),
                );
            }
        }
        value => out.push(Cow::Borrowed(value)),
    }
}

struct Checks<'a> {
    from: &'a Module,
    table: &'a SymbolTable,
    /// Reports `message` at the string `text`.
    report: &'a dyn Fn(&syn::LitStr, &str) -> TokenStream,
    out: TokenStream,
}

impl Checks<'_> {
    fn element(&mut self, node: &ElementNode) {
        let info = self.table.resolve(self.from, &node.type_path);
        for attribute in &node.attributes {
            self.value(&attribute.value);
            let ViewExpr::Expr(value) = &attribute.value else {
                continue;
            };
            // Its attributes are Environment keys, not properties.
            if node.type_path == "EnvironmentScope" {
                continue;
            }
            self.constraints(node, &attribute.name, value, info);
            let mut values = Vec::new();
            result_values(value, &mut values);
            for value in values {
                let syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(text),
                    ..
                }) = &*value
                else {
                    continue;
                };
                let Err(error) = parse_hex_color_literal(&text.value()) else {
                    continue;
                };
                let Ok(name) = syn::parse_str::<syn::Ident>(&attribute.name) else {
                    continue;
                };
                let props_macro = dsl_props_macro_path(&node.type_path, info);
                let report = (self.report)(text, &format!("`{name}`: {error}"));
                self.out.extend(quote! {
                    #props_macro!{ @if_color #name, { #report }, {} }
                });
            }
        }
        for (_, _, value) in &node.attached {
            self.value(value);
        }
        node.children.iter().for_each(|entry| self.entry(entry));
    }

    /// A literal that the constraints of a property of this crate exclude. A component of another
    /// crate checks it when it runs.
    fn constraints(
        &mut self,
        node: &ElementNode,
        name: &str,
        value: &syn::Expr,
        info: Option<&TypeInfo>,
    ) {
        let violation = info
            .and_then(|info| {
                info.effective_fields
                    .iter()
                    .find(|field| field.name == name)
            })
            .and_then(|field| crate::constraints::literal_violation(field, value));
        if let Some(violation) = violation {
            let message = format!("`{name}` of `{}`: {violation}", node.type_path);
            self.out.extend(quote! { compile_error!(#message); });
        }
    }

    fn value(&mut self, value: &ViewExpr) {
        match value {
            ViewExpr::Element(node) => self.element(node),
            ViewExpr::DeferredView(deferred) => {
                self.view(&deferred.body.lets, &deferred.body.root, None, false);
            }
            _ => {}
        }
    }

    fn entry(&mut self, entry: &ChildEntry) {
        match entry {
            ChildEntry::Literal(node) => self.element(node),
            ChildEntry::Ref(_) => {}
            ChildEntry::If {
                then_branch,
                else_branch,
                ..
            } => then_branch
                .iter()
                .chain(else_branch)
                .for_each(|entry| self.entry(entry)),
            ChildEntry::Match { arms, .. } => arms
                .iter()
                .flat_map(|arm| &arm.body)
                .for_each(|entry| self.entry(entry)),
            ChildEntry::For { body, .. } => body.iter().for_each(|entry| self.entry(entry)),
        }
    }

    fn view(
        &mut self,
        lets: &[LetBinding],
        root: &ViewBody,
        base: Option<&str>,
        base_is_composable: bool,
    ) {
        for binding in lets {
            self.element(&binding.element);
        }
        if let Some(root) = resolve_view_root_element(root, base, base_is_composable) {
            self.element(&root);
        }
    }
}

/// The checks of the view `component` itself wrote.
pub(super) fn component_checks(
    component: &ComponentDef,
    from: &Module,
    table: &SymbolTable,
) -> TokenStream {
    let own_view = from.items.iter().find_map(|item| match item {
        Item::View(view) if view.target == component.name => Some(view),
        _ => None,
    });
    let Some(view) = own_view else {
        return TokenStream::new();
    };
    // A deferred view is checked with the component that wrote it.
    if view.implicit_owner.is_some() {
        return TokenStream::new();
    }
    let span_macro = literal_span_macro_ident(&component.name);
    let mut checks = Checks {
        from,
        table,
        report: &|text, message| quote! { #span_macro!{ #text, #message } },
        out: TokenStream::new(),
    };
    let info = table.resolve(from, &component.name);
    let is_composed = info
        .is_some_and(|info| info.composed_shape.is_some() || info.host_composition_base.is_some());
    let base = component.base.as_deref().map(|base| {
        let qualified = component.base_path.as_deref().unwrap_or(base);
        match table.resolve(from, base) {
            Some(_) => base,
            None => qualified,
        }
    });
    checks.view(
        &view.lets,
        &view.root,
        base,
        is_composed && !view.is_template,
    );
    checks.out
}

/// The checks of a standalone `template_view!`, whose tokens are `source`.
pub(crate) fn template_checks(
    lets: &[LetBinding],
    root: &ViewBody,
    source: TokenStream,
    from: &Module,
    table: &SymbolTable,
) -> TokenStream {
    let mut positions = BTreeMap::new();
    malformed_literals(source, &mut positions);
    let mut checks = Checks {
        from,
        table,
        report: &|text, message| {
            let span = positions
                .get(&quote! { #text }.to_string())
                .copied()
                .unwrap_or_else(proc_macro2::Span::call_site);
            quote::quote_spanned! {span=> compile_error!(#message); }
        },
        out: TokenStream::new(),
    };
    checks.view(lets, root, None, false);
    checks.out
}
