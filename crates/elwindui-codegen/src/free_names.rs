//! The names a view body reads from around it (Issue #464).
//!
//! A `for` item, an `if let`/`match` binding, a view `let`, a closure parameter and a Rust `let`
//! each hold only within their own scope; the same name outside it is another value.

use crate::ast::{
    ChildEntry, ClosureBody, DeferredViewExpr, ElementNode, LetBinding, OnUpdateHook, ViewBody,
    ViewExpr,
};
use crate::macro_scope::{hide_bound_names, is_hidden};
use crate::owner_path::{OwnerPath, owner_paths_in_tokens};
use crate::std_macros;
use std::collections::HashSet;
use syn::visit::Visit;

/// The parts of a view that hold expressions.
#[derive(Clone, Copy)]
pub(crate) struct ViewParts<'a> {
    pub body: &'a ViewBody,
    pub lets: &'a [LetBinding],
    pub on_mount: Option<&'a syn::Block>,
    pub on_unmount: Option<&'a syn::Block>,
    pub on_update: Option<&'a OnUpdateHook>,
}

impl<'a> ViewParts<'a> {
    fn of_deferred(deferred: &'a DeferredViewExpr) -> Self {
        ViewParts {
            body: &deferred.body.root,
            lets: &deferred.body.lets,
            on_mount: deferred.body.on_mount.as_ref(),
            on_unmount: deferred.body.on_unmount.as_ref(),
            on_update: deferred.body.on_update.as_ref(),
        }
    }
}

pub(crate) struct FreeName {
    pub name: String,
    /// A Rust expression reads it, so it may be moved. An element reads a bare value by reference.
    pub in_rust: bool,
}

/// Every free name of `view`, once per way it is read, in source order. The arguments of a macro
/// that is not known to take expressions are left out.
pub(crate) fn free_names(view: ViewParts<'_>) -> Vec<FreeName> {
    let mut collector = Collector::default();
    collector.view(view);
    collector.names
}

/// The first `if let`/`match` binding of `view` whose name is also read outside its arm. Bindings
/// are addressed by name, so such a read would not reach the value it names.
pub(crate) fn binding_read_outside_its_arm(view: ViewParts<'_>) -> Option<String> {
    let bound = arm_bindings(view);
    let mut collector = Collector {
        owner_paths: true,
        ..Collector::default()
    };
    if !bound.is_empty() {
        collector.view(view);
    }
    let mut names = collector.names.into_iter().map(|free| free.name);
    names.find(|name| bound.contains(name)).or_else(|| {
        // A nested `view!` is a view of its own.
        let deferred = deferred_views(view).into_iter();
        deferred
            .map(ViewParts::of_deferred)
            .find_map(binding_read_outside_its_arm)
    })
}

pub(crate) fn outside_its_arm_message(name: &str) -> String {
    format!(
        "binding `{name}` shadows the `{name}` that this view reads outside its arm; choose another name"
    )
}

/// The names that the `if let`/`match` arms of `view` bind, a nested `view!`'s own ones apart.
pub(crate) fn arm_bindings(view: ViewParts<'_>) -> HashSet<String> {
    let mut names = HashSet::new();
    walk(view, &mut collect_arm_names(&mut names));
    names
}

fn collect_arm_names(names: &mut HashSet<String>) -> impl FnMut(Part<'_>) {
    |part| {
        if let Part::Arm(pattern) = part {
            names.extend(pattern_names(pattern));
        }
    }
}

/// The first name that a nested `view!` of `view` reads of the row or the arm it stands in, which it
/// cannot: it is built later, from the values of the component alone.
pub(crate) fn nested_view_reads_binding(view: ViewParts<'_>) -> Option<String> {
    fn of_children(entries: &[ChildEntry], bound: &[String]) -> Option<String> {
        entries.iter().find_map(|entry| match entry {
            ChildEntry::Literal(node) => of_element(node, bound),
            ChildEntry::Ref(_) => None,
            ChildEntry::If {
                then_branch,
                else_branch,
                ..
            } => of_children(then_branch, bound).or_else(|| of_children(else_branch, bound)),
            ChildEntry::Match { arms, .. } => arms.iter().find_map(|arm| {
                of_children(&arm.body, &[bound, &pattern_names(&arm.pattern)].concat())
            }),
            ChildEntry::For { binding, body, .. } => {
                of_children(body, &[bound, &[binding.clone()]].concat())
            }
        })
    }
    fn of_element(node: &ElementNode, bound: &[String]) -> Option<String> {
        let values = node.attributes.iter().map(|attribute| &attribute.value);
        values
            .into_iter()
            .find_map(|value| of_value(value, bound))
            .or_else(|| of_children(&node.children, bound))
    }
    fn of_value(value: &ViewExpr, bound: &[String]) -> Option<String> {
        match value {
            ViewExpr::Element(node)
            | ViewExpr::Closure {
                body: ClosureBody::Element(node),
                ..
            } => of_element(node, bound),
            ViewExpr::DeferredView(deferred) => {
                let mut collector = Collector {
                    owner_paths: true,
                    ..Collector::default()
                };
                collector.view(ViewParts::of_deferred(deferred));
                let mut names = collector.names.into_iter().map(|free| free.name);
                names
                    .find(|name| bound.contains(name))
                    .or_else(|| nested_view_reads_binding(ViewParts::of_deferred(deferred)))
            }
            _ => None,
        }
    }
    let lets = view.lets.iter();
    lets.map(|binding| &binding.element)
        .find_map(|element| of_element(element, &[]))
        .or_else(|| {
            let attributes = view.body.attributes.iter();
            attributes
                .map(|attribute| &attribute.value)
                .find_map(|value| of_value(value, &[]))
        })
        .or_else(|| of_children(&view.body.children, &[]))
}

fn deferred_views(view: ViewParts<'_>) -> Vec<&DeferredViewExpr> {
    let mut deferred_views = Vec::new();
    walk(view, &mut |part| {
        if let Part::Deferred(deferred) = part {
            deferred_views.push(deferred);
        }
    });
    deferred_views
}

enum Part<'a> {
    Arm(&'a str),
    Deferred(&'a DeferredViewExpr),
}

/// Visits the arms and nested `view!`s of `view`, without entering the latter.
fn walk<'a>(view: ViewParts<'a>, visit: &mut dyn FnMut(Part<'a>)) {
    for binding in view.lets {
        walk_element(&binding.element, visit);
    }
    for attribute in &view.body.attributes {
        walk_value(&attribute.value, visit);
    }
    walk_children(&view.body.children, visit);
}

fn walk_children<'a>(entries: &'a [ChildEntry], visit: &mut dyn FnMut(Part<'a>)) {
    for entry in entries {
        match entry {
            ChildEntry::Literal(node) => walk_element(node, visit),
            ChildEntry::Ref(_) => {}
            ChildEntry::If {
                then_branch,
                else_branch,
                ..
            } => {
                walk_children(then_branch, visit);
                walk_children(else_branch, visit);
            }
            ChildEntry::Match { arms, .. } => {
                for arm in arms {
                    visit(Part::Arm(&arm.pattern));
                    walk_children(&arm.body, visit);
                }
            }
            ChildEntry::For { body, .. } => walk_children(body, visit),
        }
    }
}

fn walk_value<'a>(expr: &'a ViewExpr, visit: &mut dyn FnMut(Part<'a>)) {
    match expr {
        ViewExpr::Element(node) => walk_element(node, visit),
        ViewExpr::Closure {
            body: ClosureBody::Element(node),
            ..
        } => walk_element(node, visit),
        ViewExpr::DeferredView(deferred) => visit(Part::Deferred(deferred)),
        _ => {}
    }
}

fn walk_element<'a>(node: &'a ElementNode, visit: &mut dyn FnMut(Part<'a>)) {
    for attribute in &node.attributes {
        walk_value(&attribute.value, visit);
    }
    walk_children(&node.children, visit);
}

fn pattern_names(pattern: &str) -> Vec<String> {
    syn::parse::Parser::parse_str(syn::Pat::parse_multi, pattern)
        .map(|pattern| rust_pattern_names(&pattern))
        .unwrap_or_default()
}

fn rust_pattern_names(pattern: &syn::Pat) -> Vec<String> {
    struct Names(Vec<String>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_pat_ident(&mut self, pattern: &'ast syn::PatIdent) {
            // `None` or an imported variant parses as a binding; case tells them apart, as it does
            // for the captures of a template.
            let name = pattern.ident.to_string();
            if !name.starts_with(char::is_uppercase) {
                self.0.push(name);
            }
            syn::visit::visit_pat_ident(self, pattern);
        }
        fn visit_expr(&mut self, _: &'ast syn::Expr) {}
    }
    let mut names = Names(Vec::new());
    names.visit_pat(pattern);
    names.0
}

#[derive(Default)]
struct Collector {
    names: Vec<FreeName>,
    seen: HashSet<(String, bool)>,
    scope: Vec<String>,
    /// Whether to read the owner paths (`doc.title`) in a macro whose grammar is unknown. Codegen
    /// resolves those and leaves every other token as written.
    owner_paths: bool,
    /// Inside the arguments of a macro that `std_macros::only_borrows`.
    in_borrowing_macro: bool,
}

impl Collector {
    fn read(&mut self, name: &str, in_rust: bool) {
        if !self.scope.iter().any(|bound| bound == name)
            && self.seen.insert((name.to_string(), in_rust))
        {
            self.names.push(FreeName {
                name: name.to_string(),
                in_rust,
            });
        }
    }

    fn scoped(&mut self, names: Vec<String>, visit: impl FnOnce(&mut Self)) {
        let outer = self.scope.len();
        self.scope.extend(names);
        visit(self);
        self.scope.truncate(outer);
    }

    fn view(&mut self, view: ViewParts<'_>) {
        let lets = view.lets.iter().map(|binding| binding.name.clone());
        self.scoped(lets.collect(), |this| {
            // An element of a view `let` may read the binding of the arm that it is placed in.
            let placed_in = arm_bindings(view);
            for binding in view.lets {
                let mut own = HashSet::new();
                walk_element(&binding.element, &mut collect_arm_names(&mut own));
                let bound = placed_in.difference(&own).cloned().collect();
                this.scoped(bound, |this| this.element(&binding.element));
            }
            for block in [view.on_mount, view.on_unmount].into_iter().flatten() {
                this.visit_block(block);
            }
            if let Some(hook) = view.on_update {
                this.visit_block(&hook.block);
            }
            for attribute in &view.body.attributes {
                this.value(&attribute.value);
            }
            for (_, _, value) in &view.body.attached {
                this.value(value);
            }
            this.children(&view.body.children);
        });
    }

    fn element(&mut self, element: &ElementNode) {
        for attribute in &element.attributes {
            self.value(&attribute.value);
        }
        for (_, _, value) in &element.attached {
            self.value(value);
        }
        self.children(&element.children);
    }

    fn children(&mut self, children: &[ChildEntry]) {
        for child in children {
            match child {
                ChildEntry::Literal(element) => self.element(element),
                ChildEntry::Ref(_) => {}
                ChildEntry::If {
                    condition,
                    then_branch,
                    else_branch,
                } => {
                    self.value(condition);
                    self.children(then_branch);
                    self.children(else_branch);
                }
                ChildEntry::Match { value, arms } => {
                    self.value(value);
                    for arm in arms {
                        self.scoped(pattern_names(&arm.pattern), |this| this.children(&arm.body));
                    }
                }
                ChildEntry::For {
                    binding,
                    collection,
                    body,
                } => {
                    self.value(collection);
                    self.scoped(vec![binding.clone()], |this| this.children(body));
                }
            }
        }
    }

    fn value(&mut self, value: &ViewExpr) {
        match value {
            ViewExpr::Path(path) => {
                if let Some(name) = path.first() {
                    self.read(name, false);
                }
            }
            ViewExpr::TFluent(_, args) => {
                for (_, value) in args {
                    self.value(value);
                }
            }
            ViewExpr::Expr(expr) => self.visit_expr(expr),
            ViewExpr::Closure { params, body } => {
                self.scoped(params.clone(), |this| match body {
                    ClosureBody::Expr(expr) => this.value(expr),
                    ClosureBody::Element(element) => this.element(element),
                    ClosureBody::Block(block) => this.visit_block(block),
                });
            }
            ViewExpr::Element(element) => self.element(element),
            ViewExpr::DeferredView(deferred) => self.view(ViewParts::of_deferred(deferred)),
        }
    }

    fn macro_call(&mut self, call: &syn::Macro) {
        if let Some(arguments) = std_macros::arguments(call) {
            for name in std_macros::captured_names(call, &arguments) {
                self.read(&name, true);
            }
            let outer = self.in_borrowing_macro;
            self.in_borrowing_macro = outer || std_macros::only_borrows(call);
            for argument in &arguments {
                match argument {
                    syn::Expr::Assign(named) => self.visit_expr(&named.right),
                    argument => self.visit_expr(argument),
                }
            }
            self.in_borrowing_macro = outer;
        } else if let Some(syn::Expr::Match(choice)) = std_macros::as_match(call) {
            self.matches_call(&choice);
        }
    }

    /// A bare subject of `matches!` would be moved. A capture for anything else in there would only
    /// ask for a `Clone` that the code does not need.
    fn matches_call(&mut self, choice: &syn::ExprMatch) {
        if let syn::Expr::Path(subject) = choice.expr.as_ref()
            && let Some(name) = subject.path.get_ident()
        {
            self.read(&name.to_string(), true);
        }
    }

    fn owner_path(&mut self, path: &OwnerPath) {
        if let Some(root) = path.root_name() {
            self.read(root, true);
        }
    }
}

impl<'ast> Visit<'ast> for Collector {
    fn visit_expr_path(&mut self, expression: &'ast syn::ExprPath) {
        if let Some(name) = expression.path.get_ident() {
            self.read(&name.to_string(), true);
        }
    }

    /// `assert_eq!(value.count, 1)` takes the field alone, so the value needs no `Clone` for it.
    fn visit_expr_field(&mut self, expression: &'ast syn::ExprField) {
        let of_a_name = matches!(&*expression.base, syn::Expr::Path(_));
        if !(of_a_name && self.in_borrowing_macro && !self.owner_paths) {
            self.visit_expr(&expression.base);
        }
    }

    fn visit_expr_call(&mut self, expression: &'ast syn::ExprCall) {
        // A bare function path is a callee, not a value; any other callee is an expression.
        if !matches!(&*expression.func, syn::Expr::Path(_)) {
            self.visit_expr(&expression.func);
        }
        for argument in &expression.args {
            self.visit_expr(argument);
        }
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        if !self.owner_paths || std_macros::arguments(call).is_some() {
            self.macro_call(call);
            return;
        }
        for path in owner_paths_in_tokens(&hide_bound_names(call)) {
            if !path.root_name().is_some_and(is_hidden) {
                self.owner_path(&path);
            }
        }
    }

    fn visit_expr_match(&mut self, expression: &'ast syn::ExprMatch) {
        if !self.owner_paths && std_macros::is_from_matches(expression) {
            self.matches_call(expression);
        } else {
            syn::visit::visit_expr_match(self, expression);
        }
    }

    fn visit_expr_macro(&mut self, expression: &'ast syn::ExprMacro) {
        match OwnerPath::from_marker(expression) {
            Some(path) if self.owner_paths => self.owner_path(&path),
            _ => self.visit_macro(&expression.mac),
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        // An item is visible in the whole block.
        let functions = block.stmts.iter().filter_map(|statement| match statement {
            syn::Stmt::Item(syn::Item::Fn(function)) => Some(function.sig.ident.to_string()),
            _ => None,
        });
        self.scoped(functions.collect(), |this| {
            syn::visit::visit_block(this, block)
        });
    }

    /// An item cannot read the values around it.
    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
        }
        self.scope.extend(rust_pattern_names(&local.pat));
    }

    fn visit_expr_let(&mut self, expression: &'ast syn::ExprLet) {
        self.visit_expr(&expression.expr);
        self.scope.extend(rust_pattern_names(&expression.pat));
    }

    fn visit_expr_if(&mut self, expression: &'ast syn::ExprIf) {
        self.scoped(Vec::new(), |this| {
            this.visit_expr(&expression.cond);
            this.visit_block(&expression.then_branch);
        });
        if let Some((_, otherwise)) = &expression.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_while(&mut self, expression: &'ast syn::ExprWhile) {
        self.scoped(Vec::new(), |this| {
            this.visit_expr(&expression.cond);
            this.visit_block(&expression.body);
        });
    }

    fn visit_expr_for_loop(&mut self, expression: &'ast syn::ExprForLoop) {
        self.visit_expr(&expression.expr);
        self.scoped(rust_pattern_names(&expression.pat), |this| {
            this.visit_block(&expression.body);
        });
    }

    fn visit_expr_closure(&mut self, expression: &'ast syn::ExprClosure) {
        let params = expression.inputs.iter().flat_map(rust_pattern_names);
        self.scoped(params.collect(), |this| this.visit_expr(&expression.body));
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.scoped(rust_pattern_names(&arm.pat), |this| {
            if let Some((_, guard)) = &arm.guard {
                this.visit_expr(guard);
            }
            this.visit_expr(&arm.body);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn free(expr: &str) -> Vec<String> {
        let mut collector = Collector::default();
        collector.visit_expr(&syn::parse_str(expr).unwrap());
        collector.names.into_iter().map(|free| free.name).collect()
    }

    #[test]
    fn a_name_is_free_outside_the_scope_that_binds_it() {
        assert_eq!(free("{ let a = a.next(); use_it(a, b) }"), ["a", "b"]);
        assert_eq!(free("{ { let a = 1; } a }"), ["a"]);
        assert_eq!(free("items.map(|x| x + y)"), ["items", "y"]);
        assert_eq!(free("if let Some(x) = x { x } else { z }"), ["x", "z"]);
        assert_eq!(
            free("match v { Some(x) if x > w => x, _ => u }"),
            ["v", "w", "u"]
        );
        assert_eq!(free("{ for i in list { i; } i }"), ["list", "i"]);
        assert_eq!(free("while let Some(n) = queue.pop() { n; }"), ["queue"]);
        assert_eq!(free("{ fn go() { hidden; } go; seen }"), ["seen"]);
    }

    #[test]
    fn a_macro_reads_the_names_in_its_format_string() {
        assert_eq!(free(r#"format!("{a:?} {{b}} {}", c)"#), ["a", "c"]);
        // Its grammar is unknown, so a capture is not guessed.
        assert!(free("custom!(a)").is_empty());
        let mut collector = Collector {
            owner_paths: true,
            ..Collector::default()
        };
        let expr = r#"custom!("{a}", b, c = d, e.f, |g| g.h(), i::j)"#;
        collector.visit_expr(&syn::parse_str(expr).unwrap());
        let names: Vec<_> = collector.names.iter().map(|free| &free.name).collect();
        assert_eq!(names, ["e"]);
        assert_eq!(free(r#"format!("{x} {y}", x = z)"#), ["y", "z"]);
        assert_eq!(free("matches!(a, Some(b) if b > c)"), ["a"]);
        assert!(free("matches!(a.b, c if c > d)").is_empty());
        assert_eq!(free(r#"println!("{a}", b)"#), ["a", "b"]);
        assert_eq!(free("assert_eq!(a.b, c)"), ["c"]);
        assert_eq!(free(r#"format!("{}", a.b)"#), ["a"]);
    }

    fn misread(view: &str) -> Option<String> {
        let (on_mount, on_unmount, on_update, lets, body) =
            crate::parser::parse_view_body(view).unwrap();
        binding_read_outside_its_arm(ViewParts {
            body: &body,
            lets: &lets,
            on_mount: on_mount.as_ref(),
            on_unmount: on_unmount.as_ref(),
            on_update: on_update.as_ref(),
        })
    }

    #[test]
    fn a_let_element_reads_the_binding_of_the_arm_it_is_placed_in() {
        let view = |subject: &str| {
            format!(
                "let bound = TextBlock {{ text: doc.title }};
                 VerticalLayout {{ if let Some(doc) = {subject}.selected {{ bound }} }}"
            )
        };
        assert_eq!(misread(&view("other")), None);
        assert_eq!(misread(&view("doc")).as_deref(), Some("doc"));
        let own_arm = "let list = VerticalLayout { if let Some(doc) = doc.next { Text {} } };
                       VerticalLayout { list }";
        assert_eq!(misread(own_arm).as_deref(), Some("doc"));
    }

    #[test]
    fn a_variant_pattern_binds_nothing() {
        let arms = "match model.selected { Some(s) => { Text { t: s } } None => { Text {} } }";
        assert_eq!(misread(&format!("Text {{ limit: None }} {arms}")), None);
        assert_eq!(
            misread(&format!("Text {{ limit: s }} {arms}")).as_deref(),
            Some("s")
        );
    }
}
