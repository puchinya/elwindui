//! Issue #138: Observable owner paths (`docs/specs/dsl_spec.md` §9 "Observable参照: owner path",
//! `docs/design/tools/observable_reference_design.md`).
//!
//! An owner path is a reference to a property of an Observable reached through one root — a
//! `#[bindable]`/`#[environment]` field, a store singleton (`Type::instance()`), an `if let`/`match`
//! binding or a `for` item — followed by one or more property segments, any of which may be
//! followed by `?` (optional chaining through `Option<Rc<U>>`).
//!
//! Dotted DSL paths (`ViewExpr::Path`) already name their segments. Inside an ordinary Rust
//! expression (`ViewExpr::Expr`, e.g. `format!("{}", vm.count)` or
//! `vm.document?.title.unwrap_or_default()`), the parser replaces every *maximal* owner-path chain
//! with a `__elwindui_owner_path!(..)` marker macro (see [`lower_owner_paths`]), so validation and
//! codegen recognize the chain as one unit without re-deriving it from `syn` field/try shapes at
//! every site. Whether the root really names an owner is decided later, by codegen, from the
//! component's fields: a marker whose root is not an owner (a closure parameter, a local) is
//! emitted back as the original Rust field access.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote};
use syn::visit_mut::VisitMut;

/// The marker macro name the parser substitutes for an owner-path chain inside a Rust expression.
pub const OWNER_PATH_MARKER: &str = "__elwindui_owner_path";

/// Where an owner path starts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OwnerRoot {
    /// A single identifier: a component field, a binding, a `for` item or (when it names none of
    /// those) an ordinary Rust local.
    Name(String),
    /// `Type::instance()` — the Rust type path is kept verbatim (normalized token text).
    Store(String),
}

/// One property step of an owner path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OwnerSegment {
    pub name: String,
    /// `true` when the source wrote `?` right after this segment (`vm.document?.title`): the
    /// segment yields `Option<Rc<U>>` and the rest of the chain is optional-chained.
    pub optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OwnerPath {
    pub root: OwnerRoot,
    /// `true` when the source wrote `?` right after the root itself (`selected?.title`): the root
    /// yields `Option<Rc<U>>`. Only a ControlTemplate's templated parent property is such a root.
    pub root_optional: bool,
    pub segments: Vec<OwnerSegment>,
}

impl OwnerPath {
    /// A dotted DSL path (`["vm", "document", "title"]`) — never optional.
    pub fn from_dotted(path: &[String]) -> Option<Self> {
        let (root, rest) = path.split_first()?;
        if rest.is_empty() {
            return None;
        }
        Some(Self {
            root: OwnerRoot::Name(root.clone()),
            root_optional: false,
            segments: rest
                .iter()
                .map(|name| OwnerSegment {
                    name: name.clone(),
                    optional: false,
                })
                .collect(),
        })
    }

    pub fn root_name(&self) -> Option<&str> {
        match &self.root {
            OwnerRoot::Name(name) => Some(name),
            OwnerRoot::Store(_) => None,
        }
    }

    /// Whether any segment is followed by `?`.
    pub fn is_optional(&self) -> bool {
        self.root_optional || self.segments.iter().any(|segment| segment.optional)
    }

    pub fn last_property(&self) -> &str {
        &self
            .segments
            .last()
            .expect("an owner path always has at least one segment")
            .name
    }

    /// Human-readable source form (`vm.document?.title`, `CounterStore::instance().count`).
    pub fn display(&self) -> String {
        let mut out = match &self.root {
            OwnerRoot::Name(name) => name.clone(),
            OwnerRoot::Store(path) => format!("{path}::instance()"),
        };
        if self.root_optional {
            out.push('?');
        }
        for segment in &self.segments {
            out.push('.');
            out.push_str(&segment.name);
            if segment.optional {
                out.push('?');
            }
        }
        out
    }

    /// The marker expression standing in for this path inside a Rust expression.
    pub fn to_marker(&self) -> syn::Expr {
        let marker = format_ident!("{}", OWNER_PATH_MARKER);
        let root = match &self.root {
            OwnerRoot::Name(name) => {
                let ident = format_ident!("{}", name);
                if self.root_optional {
                    quote! { name #ident ? }
                } else {
                    quote! { name #ident }
                }
            }
            OwnerRoot::Store(path) => {
                let path: syn::Path = syn::parse_str(path).expect("store root path re-parses");
                quote! { store #path }
            }
        };
        let segments = self.segments.iter().map(|segment| {
            let ident = format_ident!("{}", segment.name);
            if segment.optional {
                quote! { . #ident ? }
            } else {
                quote! { . #ident }
            }
        });
        syn::parse_quote! { #marker!(#root #(#segments)*) }
    }

    /// Decodes a marker produced by [`OwnerPath::to_marker`].
    pub fn from_marker(node: &syn::ExprMacro) -> Option<Self> {
        if !is_owner_path_marker(node) {
            return None;
        }
        let tokens: Vec<TokenTree> = node.mac.tokens.clone().into_iter().collect();
        let mut index = 0;
        let kind = match tokens.get(index) {
            Some(TokenTree::Ident(ident)) => ident.to_string(),
            _ => return None,
        };
        index += 1;
        let root = match kind.as_str() {
            "name" => match tokens.get(index) {
                Some(TokenTree::Ident(ident)) => {
                    index += 1;
                    OwnerRoot::Name(ident.to_string())
                }
                _ => return None,
            },
            "store" => {
                let start = index;
                while index < tokens.len() && !is_punct(&tokens[index], '.') {
                    index += 1;
                }
                let path: TokenStream = tokens[start..index].iter().cloned().collect();
                let path: syn::Path = syn::parse2(path).ok()?;
                OwnerRoot::Store(normalized_path(&path))
            }
            _ => return None,
        };
        let root_optional = tokens.get(index).is_some_and(|tree| is_punct(tree, '?'));
        if root_optional {
            index += 1;
        }
        let mut segments = Vec::new();
        while index < tokens.len() {
            if !is_punct(&tokens[index], '.') {
                return None;
            }
            index += 1;
            let name = match tokens.get(index) {
                Some(TokenTree::Ident(ident)) => ident.to_string(),
                _ => return None,
            };
            index += 1;
            let optional = tokens.get(index).is_some_and(|tree| is_punct(tree, '?'));
            if optional {
                index += 1;
            }
            segments.push(OwnerSegment { name, optional });
        }
        (!segments.is_empty()).then_some(Self {
            root,
            root_optional,
            segments,
        })
    }

    /// The original Rust expression this path was lowered from, used when its root turns out not
    /// to be an owner (`root` is then emitted exactly as written).
    pub fn original_rust(&self, root: TokenStream) -> TokenStream {
        let mut value = root;
        if self.root_optional {
            value = quote! { #value? };
        }
        for segment in &self.segments {
            let ident = format_ident!("{}", segment.name);
            value = quote! { #value.#ident };
            if segment.optional {
                value = quote! { #value? };
            }
        }
        value
    }
}

fn is_punct(tree: &TokenTree, ch: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ch)
}

/// Token text of a type path without spacing differences, e.g. `crate::app::CounterStore`.
pub fn normalized_path(path: &syn::Path) -> String {
    let mut out = String::new();
    if path.leading_colon.is_some() {
        out.push_str("::");
    }
    for (index, segment) in path.segments.iter().enumerate() {
        if index > 0 {
            out.push_str("::");
        }
        out.push_str(&segment.ident.to_string());
    }
    out
}

pub fn is_owner_path_marker(node: &syn::ExprMacro) -> bool {
    node.mac
        .path
        .get_ident()
        .is_some_and(|ident| ident == OWNER_PATH_MARKER)
}

/// Matches `expr` as an owner-path chain: `root(.segment ?)*` where `root` is a bare identifier or
/// `TypePath::instance()`. Returns `None` for anything else, including a chain with no segment
/// (`vm`, `Store::instance()`), a trailing `?` with nothing after it, and tuple-index members.
fn match_chain(expr: &syn::Expr) -> Option<OwnerPath> {
    match expr {
        syn::Expr::Field(field) => {
            let syn::Member::Named(member) = &field.member else {
                return None;
            };
            let (base, optional_before) = match field.base.as_ref() {
                syn::Expr::Try(try_expr) => (try_expr.expr.as_ref(), true),
                other => (other, false),
            };
            let mut root_optional = false;
            let mut path = match base {
                syn::Expr::Field(_) => match_chain(base)?,
                syn::Expr::Path(path) if path.qself.is_none() && path.attrs.is_empty() => {
                    let ident = path.path.get_ident()?;
                    if ident == "self" {
                        return None;
                    }
                    root_optional = optional_before;
                    OwnerPath {
                        root: OwnerRoot::Name(ident.to_string()),
                        root_optional: false,
                        segments: Vec::new(),
                    }
                }
                syn::Expr::Call(call) if call.args.is_empty() => {
                    let syn::Expr::Path(function) = call.func.as_ref() else {
                        return None;
                    };
                    if function.qself.is_some() || function.path.segments.len() < 2 {
                        return None;
                    }
                    let last = function.path.segments.last()?;
                    if last.ident != "instance" || !last.arguments.is_none() {
                        return None;
                    }
                    let mut type_path = function.path.clone();
                    type_path.segments.pop();
                    type_path.segments.pop_punct();
                    if type_path
                        .segments
                        .iter()
                        .any(|segment| !segment.arguments.is_none())
                    {
                        return None;
                    }
                    OwnerPath {
                        root: OwnerRoot::Store(normalized_path(&type_path)),
                        root_optional: false,
                        segments: Vec::new(),
                    }
                }
                _ => return None,
            };
            if root_optional {
                path.root_optional = true;
            } else if optional_before {
                path.segments.last_mut()?.optional = true;
            }
            path.segments.push(OwnerSegment {
                name: member.to_string(),
                optional: false,
            });
            Some(path)
        }
        _ => None,
    }
}

struct Lowerer;

impl VisitMut for Lowerer {
    fn visit_expr_mut(&mut self, node: &mut syn::Expr) {
        if let Some(path) = match_chain(node) {
            *node = path.to_marker();
            return;
        }
        syn::visit_mut::visit_expr_mut(self, node);
    }

    fn visit_expr_macro_mut(&mut self, node: &mut syn::ExprMacro) {
        if is_owner_path_marker(node) {
            return;
        }
        // `format!`/`format_args!`/`vec!` arguments are ordinary expressions; lower them so their
        // owner paths are recognized the same way as anywhere else. Every other macro's tokens are
        // left alone (they are scanned, not parsed — `docs/specs/dsl_spec.md` §9).
        let name = node
            .mac
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string());
        if !matches!(name.as_deref(), Some("format" | "format_args" | "vec")) {
            return;
        }
        use syn::parse::Parser as _;
        let Ok(mut arguments) =
            syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
                .parse2(node.mac.tokens.clone())
        else {
            return;
        };
        for argument in arguments.iter_mut() {
            if let syn::Expr::Assign(named) = argument {
                self.visit_expr_mut(&mut named.right);
            } else {
                self.visit_expr_mut(argument);
            }
        }
        node.mac.tokens = quote! { #arguments };
    }
}

/// Replaces every maximal owner-path chain in `expr` with its [`OwnerPath::to_marker`] form.
pub fn lower_owner_paths(expr: &mut syn::Expr) {
    Lowerer.visit_expr_mut(expr);
}

/// Turns every marker in an item back into the field access it was: an item reads nothing from the
/// view around it. A store is not a part of the view, so `read_store` gives the value of its path,
/// also in the arguments of a macro that is an expression.
pub fn restore_owner_paths(
    item: &mut syn::Item,
    read_store: &mut dyn FnMut(&OwnerPath) -> Option<TokenStream>,
) {
    struct Restorer<'a>(&'a mut dyn FnMut(&OwnerPath) -> Option<TokenStream>);
    impl Restorer<'_> {
        fn store(&mut self, path: &OwnerPath) -> Option<TokenStream> {
            matches!(path.root, OwnerRoot::Store(_)).then(|| (self.0)(path))?
        }
    }
    impl VisitMut for Restorer<'_> {
        fn visit_expr_mut(&mut self, node: &mut syn::Expr) {
            if let syn::Expr::Macro(mac) = node
                && let Some(path) = OwnerPath::from_marker(mac)
            {
                let restored = match self.store(&path) {
                    Some(value) => quote! { (#value) },
                    None => path.original_rust(match &path.root {
                        OwnerRoot::Name(name) => {
                            let name = format_ident!("{name}");
                            quote! { #name }
                        }
                        OwnerRoot::Store(type_path) => {
                            let type_path: syn::Path =
                                syn::parse_str(type_path).expect("a store path parses");
                            quote! { #type_path::instance() }
                        }
                    }),
                };
                *node = syn::parse2(restored).expect("restored owner-path expression parses");
                return;
            }
            syn::visit_mut::visit_expr_mut(self, node);
        }

        /// A definition (`macro_rules!`) and a macro in statement position stay as written.
        fn visit_macro_mut(&mut self, _: &mut syn::Macro) {}

        fn visit_expr_macro_mut(&mut self, node: &mut syn::ExprMacro) {
            let mac = &mut node.mac;
            use syn::parse::Parser as _;
            if format_or_vec(mac) {
                let arguments =
                    syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
                        .parse2(mac.tokens.clone());
                if let Ok(mut arguments) = arguments {
                    for argument in arguments.iter_mut() {
                        self.visit_expr_mut(argument);
                    }
                    mac.tokens = quote! { #arguments };
                    return;
                }
            }
            let tokens = mac.tokens.clone();
            mac.tokens =
                rewrite_owner_paths_in_tokens(tokens, &mut |path| self.store(path), &mut vec![]);
        }
    }
    Restorer(read_store).visit_item_mut(item);
}

fn format_or_vec(mac: &syn::Macro) -> bool {
    let name = mac.path.segments.last();
    name.is_some_and(|name| {
        ["format", "format_args", "vec"]
            .iter()
            .any(|known| name.ident == known)
    })
}

/// Every owner path in `expr` (markers, including those nested in `format!`-family arguments).
pub fn owner_paths_in_expr(expr: &syn::Expr) -> Vec<OwnerPath> {
    struct Collector(Vec<OwnerPath>);
    impl<'ast> syn::visit::Visit<'ast> for Collector {
        fn visit_expr_macro(&mut self, node: &'ast syn::ExprMacro) {
            if let Some(path) = OwnerPath::from_marker(node) {
                self.0.push(path);
                return;
            }
            let name = node
                .mac
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string());
            if !matches!(name.as_deref(), Some("format" | "format_args" | "vec")) {
                self.0.extend(owner_paths_in_tokens(&node.mac.tokens));
                return;
            }
            use syn::parse::Parser as _;
            if let Ok(arguments) =
                syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
                    .parse2(node.mac.tokens.clone())
            {
                for argument in &arguments {
                    self.visit_expr(argument);
                }
            }
        }
    }
    let mut collector = Collector(Vec::new());
    syn::visit::Visit::visit_expr(&mut collector, expr);
    collector.0
}

/// Issue #138 (`docs/specs/dsl_spec.md` §9 "式の走査とマクロ"): finds owner-path token sequences in
/// an opaque macro's arguments — `root (. ident ?)+` and `Type :: Path :: instance ( ) (. ident)+` —
/// and replaces each one `replace` returns tokens for. A sequence that is preceded by `.`/`::`
/// (a field of something else) or whose final segment is called (`vm.save()`: the call stays, its
/// receiver is the chain) is matched only up to its last plain field. Groups are scanned
/// recursively. Returns the rewritten tokens and every path found (replaced or not).
pub fn rewrite_owner_paths_in_tokens(
    tokens: TokenStream,
    replace: &mut dyn FnMut(&OwnerPath) -> Option<TokenStream>,
    found: &mut Vec<OwnerPath>,
) -> TokenStream {
    use proc_macro2::Group;
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out: Vec<TokenTree> = Vec::new();
    let mut index = 0;
    while index < trees.len() {
        if let Some((path, consumed)) = match_token_chain(&trees, index) {
            found.push(path.clone());
            match replace(&path) {
                Some(replacement) => {
                    out.push(TokenTree::Group(Group::new(
                        proc_macro2::Delimiter::Parenthesis,
                        replacement,
                    )));
                }
                None => out.extend(trees[index..index + consumed].iter().cloned()),
            }
            index += consumed;
            continue;
        }
        match &trees[index] {
            TokenTree::Group(group) => {
                let inner = rewrite_owner_paths_in_tokens(group.stream(), replace, found);
                let mut rebuilt = Group::new(group.delimiter(), inner);
                rebuilt.set_span(group.span());
                out.push(TokenTree::Group(rebuilt));
            }
            other => out.push(other.clone()),
        }
        index += 1;
    }
    out.into_iter().collect()
}

/// Replaces the value `name` in an opaque macro's arguments. A field, a method or a path segment
/// of that name (`x.name`, `name::f`), a field label (`name: 1`) and a named argument (`name = 1`)
/// are something else.
pub fn replace_name_in_tokens(tokens: TokenStream, name: &str, value: &TokenStream) -> TokenStream {
    use proc_macro2::{Delimiter, Group};
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let punct = |at: Option<usize>, ch: char| {
        at.and_then(|at| trees.get(at))
            .is_some_and(|tree| is_punct(tree, ch))
    };
    let is_value = |index: usize| {
        let before = index.checked_sub(1);
        // `..name` is a range, `x.name` a field.
        let field = punct(before, '.') && !punct(index.checked_sub(2), '.');
        let next = Some(index + 1);
        let assigned = punct(next, '=') && !punct(Some(index + 2), '=');
        !(field || punct(before, ':') && punct(index.checked_sub(2), ':'))
            && !(punct(next, ':') || assigned)
    };
    (0..trees.len())
        .map(|index| match &trees[index] {
            TokenTree::Ident(ident) if ident == name && is_value(index) => {
                TokenTree::Group(Group::new(Delimiter::Parenthesis, value.clone()))
            }
            TokenTree::Group(group) => {
                let inner = replace_name_in_tokens(group.stream(), name, value);
                let mut rebuilt = Group::new(group.delimiter(), inner);
                rebuilt.set_span(group.span());
                TokenTree::Group(rebuilt)
            }
            other => other.clone(),
        })
        .collect()
}

/// Every owner-path token sequence in an opaque macro's arguments.
pub fn owner_paths_in_tokens(tokens: &TokenStream) -> Vec<OwnerPath> {
    let mut found = Vec::new();
    rewrite_owner_paths_in_tokens(tokens.clone(), &mut |_| None, &mut found);
    found
}

fn is_joint_colon_pair(trees: &[TokenTree], at: usize) -> bool {
    matches!(
        (trees.get(at), trees.get(at + 1)),
        (Some(TokenTree::Punct(a)), Some(TokenTree::Punct(b)))
            if a.as_char() == ':' && b.as_char() == ':'
    )
}

/// `(path, tokens consumed)` for an owner chain starting at `start`.
fn match_token_chain(trees: &[TokenTree], start: usize) -> Option<(OwnerPath, usize)> {
    let TokenTree::Ident(first) = &trees[start] else {
        return None;
    };
    if first == "self" {
        return None;
    }
    // Not a field/path continuation of something before it. `label: vm.a` and `0..vm.a` are not.
    let before = |offset: usize, ch: char| {
        start
            .checked_sub(offset)
            .is_some_and(|at| is_punct(&trees[at], ch))
    };
    if before(1, '.') && !before(2, '.') || before(1, ':') && before(2, ':') {
        return None;
    }
    let mut index = start + 1;
    let root = if is_joint_colon_pair(trees, index) {
        // `Type :: Path :: instance ( )`
        let mut segments = vec![first.to_string()];
        while is_joint_colon_pair(trees, index) {
            let TokenTree::Ident(ident) = trees.get(index + 2)? else {
                return None;
            };
            segments.push(ident.to_string());
            index += 3;
        }
        if segments.last().map(String::as_str) != Some("instance") {
            return None;
        }
        match trees.get(index) {
            Some(TokenTree::Group(group))
                if group.delimiter() == proc_macro2::Delimiter::Parenthesis
                    && group.stream().is_empty() =>
            {
                index += 1;
            }
            _ => return None,
        }
        segments.pop();
        OwnerRoot::Store(segments.join("::"))
    } else {
        OwnerRoot::Name(first.to_string())
    };
    let mut path = OwnerPath {
        root,
        root_optional: false,
        segments: Vec::new(),
    };
    let mut consumed_until = index;
    loop {
        let optional = matches!(trees.get(index), Some(tree) if is_punct(tree, '?'));
        let dot_at = if optional { index + 1 } else { index };
        if !matches!(trees.get(dot_at), Some(tree) if is_punct(tree, '.')) {
            break;
        }
        let Some(TokenTree::Ident(field)) = trees.get(dot_at + 1) else {
            break;
        };
        // A called final segment is a method of the chain, not a property.
        let called = matches!(
            trees.get(dot_at + 2),
            Some(TokenTree::Group(group)) if group.delimiter() == proc_macro2::Delimiter::Parenthesis
        );
        if called {
            break;
        }
        if optional {
            match path.segments.last_mut() {
                Some(last) => last.optional = true,
                None => break,
            }
        }
        path.segments.push(OwnerSegment {
            name: field.to_string(),
            optional: false,
        });
        index = dot_at + 2;
        consumed_until = index;
    }
    if path.segments.is_empty() {
        return None;
    }
    Some((path, consumed_until - start))
}

/// Whether a token stream (an opaque macro's arguments) mentions `name` as an identifier.
pub fn tokens_mention_ident(tokens: &TokenStream, name: &str) -> bool {
    tokens.clone().into_iter().any(|tree| match tree {
        TokenTree::Ident(ident) => ident == name,
        TokenTree::Group(group) => tokens_mention_ident(&group.stream(), name),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lowered(source: &str) -> String {
        let mut expr: syn::Expr = syn::parse_str(source).unwrap();
        lower_owner_paths(&mut expr);
        quote!(#expr).to_string()
    }

    #[test]
    fn lowers_a_field_chain_and_a_store_path() {
        assert_eq!(
            lowered("vm.count"),
            "__elwindui_owner_path ! (name vm . count)"
        );
        assert_eq!(
            lowered("crate::app::CounterStore::instance().count"),
            "__elwindui_owner_path ! (store crate :: app :: CounterStore . count)"
        );
    }

    #[test]
    fn lowers_only_the_maximal_chain_and_keeps_the_outer_expression() {
        assert_eq!(
            lowered("vm.document?.title.unwrap_or_default()"),
            "__elwindui_owner_path ! (name vm . document ? . title) . unwrap_or_default ()"
        );
    }

    #[test]
    fn lowers_inside_format_arguments() {
        assert_eq!(
            lowered("format!(\"{} {}\", vm.count, Store::instance().total)"),
            "format ! (\"{} {}\" , __elwindui_owner_path ! (name vm . count) , __elwindui_owner_path ! (store Store . total))"
        );
    }

    #[test]
    fn leaves_non_chains_alone() {
        assert_eq!(lowered("vm"), "vm");
        assert_eq!(lowered("self.count"), "self . count");
        assert_eq!(lowered("foo().count"), "foo () . count");
        assert_eq!(lowered("X::new().count"), "X :: new () . count");
        assert_eq!(lowered("pair.0"), "pair . 0");
        assert_eq!(
            lowered("vm.document?"),
            "__elwindui_owner_path ! (name vm . document) ?"
        );
        assert_eq!(lowered("my_macro!(vm.count)"), "my_macro ! (vm . count)");
    }

    #[test]
    fn marker_round_trips() {
        for source in [
            "vm.count",
            "vm.document?.title",
            "a.b?.c?.d",
            "crate::m::S::instance().x.y",
        ] {
            let expr: syn::Expr = syn::parse_str(source).unwrap();
            let path = match_chain(&expr).unwrap();
            let syn::Expr::Macro(marker) = path.to_marker() else {
                panic!("marker is a macro expression");
            };
            assert_eq!(
                OwnerPath::from_marker(&marker).as_ref(),
                Some(&path),
                "{source}"
            );
        }
    }

    #[test]
    fn display_uses_source_syntax() {
        let expr: syn::Expr = syn::parse_str("Store::instance().doc?.title").unwrap();
        assert_eq!(
            match_chain(&expr).unwrap().display(),
            "Store::instance().doc?.title"
        );
    }

    #[test]
    fn finds_owner_paths_in_opaque_macro_tokens() {
        let tokens: TokenStream = syn::parse_str(
            "\"{} {}\", vm.document?.title, crate::app::Store::instance().count, vm.save(), x.vm.count, self.a.b",
        )
        .unwrap();
        let paths: Vec<String> = owner_paths_in_tokens(&tokens)
            .iter()
            .map(OwnerPath::display)
            .collect();
        assert_eq!(
            paths,
            [
                "vm.document?.title",
                "crate::app::Store::instance().count",
                "x.vm.count"
            ],
            "`vm.save()` is a call and `self.a.b` is never an owner; `x.vm.count` is found as an              `x`-rooted chain (codegen decides whether `x` is an owner)"
        );
    }

    #[test]
    fn replaces_only_the_value_of_a_name_in_opaque_macro_tokens() {
        let replaced = |source: &str| {
            let tokens: TokenStream = syn::parse_str(source).unwrap();
            replace_name_in_tokens(tokens, "c", &quote! { p }).to_string()
        };
        let same = |source: &str| {
            let tokens: TokenStream = syn::parse_str(source).unwrap();
            assert_eq!(replaced(source), tokens.to_string());
        };
        assert_eq!(
            replaced("c.p(), [c], 0..c, c == 1"),
            quote! { (p).p(), [(p)], 0..(p), (p) == 1 }.to_string()
        );
        same("x.c, x::c, c::new(), S { c: 1 }, c = 1, \"{c}\", cc");
    }

    #[test]
    fn rewrites_only_replaced_paths_in_opaque_macro_tokens() {
        let tokens: TokenStream = syn::parse_str("vm.count + other.count").unwrap();
        let mut found = Vec::new();
        let rewritten = rewrite_owner_paths_in_tokens(
            tokens,
            &mut |path| (path.root_name() == Some("vm")).then(|| quote! { self.vm.count() }),
            &mut found,
        );
        assert_eq!(
            rewritten.to_string(),
            "(self . vm . count ()) + other . count"
        );
        assert_eq!(found.len(), 2);
    }
}
