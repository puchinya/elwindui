//! The `#[computed]` fields of a component (`docs/specs/dsl_spec.md` §3/§9, Issue #468).
//!
//! An expression may read the component's own fields, an owner path (`vm.count`,
//! `Store::instance().max`) and what an ancestor declares. The setter of an own field computes what
//! depends on it again. For the other two the component watches where the value comes from
//! ([`ComputedWatch`]): the change computes the fields again and then notifies them as changes of
//! the component itself, which is all the view has to know. The watch starts before the view
//! subscribes to anything, so no notification reaches a view that would still show the old value.
//!
//! A field marked `#[overrides]` belongs to the ancestor that declares it. This component gives
//! that ancestor another expression (`ComputedOverride`) and asks it to compute and to notify the
//! field when a value the expression reads has changed.

use super::*;

/// What a `#[computed]` expression of a component may read besides the component's own fields.
pub(super) struct ComputedScope {
    /// Own fields that hold an owner: `#[bindable]`, and `#[environment]` of an `Rc`.
    owners: HashSet<String>,
    /// The `#[bindable]` fields that only an ancestor declares.
    inherited_bindables: HashSet<String>,
    /// The `#[overrides]` fields: read from the base, computed here.
    overrides: HashSet<String>,
    /// The shape macro of the immediate base, which resolves a name an ancestor declares and
    /// leaves any other name as it is written.
    base: Option<TokenStream>,
}

impl ComputedScope {
    pub(super) fn new(
        fields: &[FieldDef],
        overrides: &[FieldDef],
        inherited_bindables: HashSet<String>,
        base: Option<TokenStream>,
    ) -> Self {
        let holds_owner = |field: &&FieldDef| {
            field
                .attrs
                .iter()
                .any(|attr| matches!(attr, Attr::Bindable))
                || (field.kind == FieldKind::Environment && strip_rc_wrapper(&field.ty) != field.ty)
        };
        Self {
            owners: fields
                .iter()
                .filter(holds_owner)
                .map(|field| field.name.clone())
                .collect(),
            overrides: overrides.iter().map(|field| field.name.clone()).collect(),
            inherited_bindables,
            base,
        }
    }

    fn holds_owner(&self, name: &str) -> bool {
        self.owners.contains(name) || self.inherited_bindables.contains(name)
    }
}

/// What an expression reads.
#[derive(Clone, Default)]
pub(super) struct Reads {
    /// Fields of the same item, the roots of `paths` included.
    pub(super) fields: BTreeSet<String>,
    pub(super) paths: Vec<OwnerPath>,
    /// Names that an ancestor may declare. An override is one of `fields` too.
    pub(super) inherited: BTreeSet<String>,
    /// Calls such as `vm.count()`, whose value cannot be followed.
    pub(super) owner_calls: Vec<String>,
    /// Owners that a `let` names anew, after which nothing tells what is read through them.
    pub(super) owner_aliases: Vec<String>,
}

impl Reads {
    /// Whether a change may come from outside the component's own setters.
    fn is_watched(&self) -> bool {
        !self.paths.is_empty() || !self.inherited.is_empty()
    }
}

/// How an expression is to read the values.
pub(super) enum Access<'a> {
    /// Through the getters of this receiver.
    Getters(&'a syn::Ident),
    /// From the locals of a constructor, before the component exists. Each read takes a copy, so a
    /// value can be read any number of times and still initialize its field; `copied` are the
    /// fields whose type copies itself. `base` is the local that holds the base value.
    Locals {
        copied: &'a HashSet<String>,
        base: &'a syn::Ident,
    },
}

impl FieldRefRewriter<'_> {
    /// The value of `name`, if an ancestor declares it.
    pub(super) fn inherited_read(&mut self, name: &syn::Ident) -> Option<syn::Expr> {
        let shape = self.scope?.base.as_ref()?;
        let text = name.to_string();
        let may_be_field = text.starts_with(|first: char| first.is_ascii_lowercase())
            && !matches!(text.as_str(), "self" | "crate" | "super")
            && !self.is_bound(&text);
        if !may_be_field {
            return None;
        }
        if self.scope?.overrides.contains(&text) {
            self.reads.fields.insert(text.clone());
        }
        self.reads.inherited.insert(text);
        let base = match &self.access {
            Access::Getters(receiver) => quote! { #receiver.base },
            Access::Locals { base, .. } => quote! { #base },
        };
        Some(syn::parse_quote! { #shape!(@inherited_get #base, #name) })
    }

    /// The owner that `value` is as a whole: `vm`, `&vm`, `vm.clone()`, `Rc::clone(&vm)`.
    fn whole_owner(&self, scope: &ComputedScope, value: &syn::Expr) -> Option<String> {
        match value {
            syn::Expr::Paren(paren) => self.whole_owner(scope, &paren.expr),
            syn::Expr::Group(group) => self.whole_owner(scope, &group.expr),
            syn::Expr::Reference(reference) => self.whole_owner(scope, &reference.expr),
            syn::Expr::MethodCall(call) if call.method == "clone" && call.args.is_empty() => {
                self.whole_owner(scope, &call.receiver)
            }
            syn::Expr::Call(call) => {
                let syn::Expr::Path(function) = &*call.func else {
                    return None;
                };
                let path = &function.path.segments;
                let clones = path.len() > 1 && path.last()?.ident == "clone";
                let argument = call
                    .args
                    .first()
                    .filter(|_| clones && call.args.len() == 1)?;
                self.whole_owner(scope, argument)
            }
            syn::Expr::Path(path) => {
                let name = path.path.get_ident()?.to_string();
                (scope.holds_owner(&name) && !self.is_bound(&name)).then_some(name)
            }
            _ => None,
        }
    }

    /// Records the owner that a `let` gives another name.
    pub(super) fn record_owner_alias(&mut self, value: &syn::Expr) {
        if let Some(owner) = self.scope.and_then(|scope| self.whole_owner(scope, value)) {
            self.reads.owner_aliases.push(owner);
        }
    }

    /// Records `vm.count()`. A `clone` of the owner itself reads none of its values.
    pub(super) fn record_owner_call(&mut self, node: &syn::Expr) {
        let (Some(scope), syn::Expr::MethodCall(call)) = (self.scope, node) else {
            return;
        };
        let Some(root) = self.whole_owner(scope, &call.receiver) else {
            return;
        };
        if call.args.is_empty() && call.turbofish.is_none() && call.method != "clone" {
            self.reads
                .owner_calls
                .push(format!("{root}.{}", call.method));
        }
    }

    /// The value of an owner path, unless its root is something else here.
    pub(super) fn owner_path_read(&mut self, node: &syn::Expr) -> Option<syn::Expr> {
        let scope = self.scope?;
        let path = crate::owner_path::match_chain(node)?;
        let root = match &path.root {
            _ if path.root_optional => return None,
            OwnerRoot::Store(store) => store_instance_tokens(store),
            OwnerRoot::Name(name) => {
                let ident = format_ident!("{}", name);
                if scope.owners.contains(name) {
                    self.field_read(&ident)?.to_token_stream()
                } else if scope.inherited_bindables.contains(name) {
                    self.inherited_read(&ident)?.to_token_stream()
                } else {
                    return None;
                }
            }
        };
        let value = path.segments.iter().fold(root, |value, segment| {
            let getter = format_ident!("{}", segment.name);
            let optional = segment.optional.then(|| quote! { ? });
            quote! { #value.#getter() #optional }
        });
        let value = if path.is_optional() {
            syn::parse_quote! {
                (|| -> ::core::option::Option<_> { ::core::option::Option::Some(#value) })()
            }
        } else {
            syn::parse_quote! { #value }
        };
        self.reads.paths.push(path);
        Some(value)
    }
}

/// `expr` reading every value through `access`, and what it reads.
pub(super) fn rewrite(
    expr: &syn::Expr,
    field_names: &HashSet<&str>,
    scope: Option<&ComputedScope>,
    access: Access<'_>,
) -> (syn::Expr, Reads) {
    let mut expr = expr.clone();
    let mut rewriter = FieldRefRewriter::new(field_names, access, scope);
    rewriter.visit_expr_mut(&mut expr);
    let reads = rewriter.reads;
    (expr, reads)
}

pub(super) fn reads(
    expr: &syn::Expr,
    field_names: &HashSet<&str>,
    scope: Option<&ComputedScope>,
) -> Reads {
    rewrite(
        expr,
        field_names,
        scope,
        Access::Getters(&format_ident!("self")),
    )
    .1
}

/// The `let` statements that give the fields with an initializer their first values.
pub(super) struct InitialValues {
    pub(super) before_base: TokenStream,
    /// The `#[computed]` fields that read the base value, and what follows from them.
    pub(super) after_base: TokenStream,
}

/// Each field is computed after the fields it reads, wherever they are declared
/// (`validate::check_computed_reads` rejects a cycle).
pub(super) fn initial_values(
    fields: &[&FieldDef],
    environment: &[&FieldDef],
    field_names: &HashSet<&str>,
    scope: Option<&ComputedScope>,
    base: &syn::Ident,
    environment_value: impl Fn(&syn::Type) -> TokenStream,
) -> InitialValues {
    fn visit(
        index: usize,
        reads: &[(String, Reads)],
        visited: &mut [bool],
        order: &mut Vec<usize>,
    ) {
        if std::mem::replace(&mut visited[index], true) {
            return;
        }
        for (next, (name, _)) in reads.iter().enumerate() {
            if reads[index].1.fields.contains(name) {
                visit(next, reads, visited, order);
            }
        }
        order.push(index);
    }

    let copied: HashSet<String> = fields
        .iter()
        .chain(environment)
        .filter(|field| is_primitive_type(&field.ty))
        .map(|field| field.name.clone())
        .collect();
    let (values, reads): (Vec<syn::Expr>, Vec<(String, Reads)>) = fields
        .iter()
        .map(|field| {
            let Some(Initializer::Expr(expr)) = &field.initializer else {
                unreachable!("only fields with an initializer expression have a first value");
            };
            let scope = scope.filter(|_| field.kind == FieldKind::Computed);
            let access = Access::Locals {
                copied: &copied,
                base,
            };
            let expr = coerce_to_owned_string(&field.ty, expr.clone());
            let (value, reads) = rewrite(&expr, field_names, scope, access);
            (value, (field.name.clone(), reads))
        })
        .unzip();
    let mut visited = vec![false; fields.len()];
    let mut order = Vec::new();
    for index in 0..fields.len() {
        visit(index, &reads, &mut visited, &mut order);
    }

    let mut initial = InitialValues {
        before_base: TokenStream::new(),
        after_base: TokenStream::new(),
    };
    let mut late: HashSet<&str> = HashSet::new();
    for index in order {
        let field = fields[index];
        let (name, reads) = &reads[index];
        let value = &values[index];
        let value = if field.kind == FieldKind::Computed {
            let dependencies: Vec<String> = reads.fields.iter().cloned().collect();
            initial_computed_value(
                quote! { #value },
                &dependencies,
                environment,
                &environment_value,
            )
        } else {
            quote! { #value }
        };
        let ident = format_ident!("{}", name);
        let ty: syn::Type = syn::parse_str(&field.ty).expect("field type must parse");
        let statement = quote! { let #ident: #ty = #value; };
        if !reads.inherited.is_empty() || reads.fields.iter().any(|read| late.contains(&**read)) {
            late.insert(name);
            initial.after_base.extend(statement);
        } else {
            initial.before_base.extend(statement);
        }
    }
    initial
}

/// Where the values come from that the `#[computed]` fields of a component read beyond its own
/// fields, and the generated code that follows them.
#[derive(Default)]
pub(super) struct ComputedWatch {
    pub(super) field_decls: TokenStream,
    pub(super) field_inits: TokenStream,
    pub(super) methods: TokenStream,
    /// Run with `self` once the environment is known, before the base and the view are built.
    pub(super) start: TokenStream,
    /// Run with `self` once the base is mounted, which may have given its fields other values.
    pub(super) after_base_mount: TokenStream,
    pub(super) unmount: TokenStream,
    /// For each `#[environment]` field that holds a watched owner: run after it got its value.
    pub(super) rebind_environment: HashMap<String, TokenStream>,
}

/// `fields` are the component's own `#[computed]` fields and its overrides.
pub(super) fn watch(
    fields: &[&FieldDef],
    field_names: &HashSet<&str>,
    dependents: &ComputedDependents,
    scope: &ComputedScope,
    ctx: &ViewCtx,
    property_enum: &syn::Ident,
    is_composed: bool,
) -> ComputedWatch {
    let reads: Vec<(&str, Reads)> = fields
        .iter()
        .filter_map(|field| match &field.initializer {
            Some(Initializer::Expr(expr)) => {
                Some((field.name.as_str(), reads(expr, field_names, Some(scope))))
            }
            _ => None,
        })
        .filter(|(_, reads)| reads.is_watched())
        .collect();
    if reads.is_empty() {
        return ComputedWatch::default();
    }
    let this = format_ident!("self");
    // A change of one property may come with changes of others that are still to be notified
    // (`set_count` of a viewmodel whose `#[computed]` follows `count`). Everything that reads the
    // same source is computed again, so that no notification shows old and new values together.
    let update = |sources: &[&str], same_source: &[&str]| {
        let recompute = dependents.recompute(&dependents.following(same_source), &this);
        let notify = dependents.notify(&dependents.following(sources), property_enum, &this);
        quote! { #recompute #notify }
    };
    let recompute = |sources: &[&str]| dependents.recompute(&dependents.following(sources), &this);

    let mut graph = OwnerGraph::default();
    let resolved: Vec<(&str, Vec<ResolvedOwnerPath>)> = reads
        .iter()
        .map(|(name, reads)| {
            let paths = reads.paths.iter();
            (
                *name,
                paths
                    .filter_map(|path| resolve_owner_path(path, ctx))
                    .collect(),
            )
        })
        .collect();
    for path in resolved.iter().flat_map(|(_, paths)| paths) {
        graph.add_path(path);
    }
    let index_of = |name: &str| {
        let index = graph.nodes.iter().position(|node| node.name == name);
        index.expect("the node of an owner path is in its graph")
    };

    let self_mode = EmitMode::WithSelf(quote! { self });
    let mut bind_arms = TokenStream::new();
    let mut child_arms = TokenStream::new();
    let mut change_arms = TokenStream::new();
    let mut roots = Vec::new();
    let mut rebind_environment = HashMap::new();
    for (index, node) in graph.nodes.iter().enumerate() {
        let readers = |is_read: &dyn Fn((&str, &str)) -> bool| -> Vec<&str> {
            resolved
                .iter()
                .filter(|(_, paths)| paths.iter().any(|path| path.dependencies().any(is_read)))
                .map(|(name, _)| *name)
                .collect()
        };
        let owner = owner_node_option_value(&graph, &node.name, ctx, &self_mode);
        bind_arms.extend(quote! {
            #index => {
                let owner = #owner;
                slot.rebind(owner.as_ref(), move |owner, token| {
                    (&elwindui::core::reactive::ItemObservation(owner))
                        .observe_item(move |property: &'static str| dispatch(#index, token, property))
                })
            }
        });
        let children = node.children.iter().map(|(_, child)| index_of(child));
        child_arms.extend(quote! {
            #index => { #(self.__elwindui_bind_computed_owner(#children);)* }
        });
        for property in &node.properties {
            let children = graph.children_through(&node.name, property);
            let children = children.iter().map(|child| index_of(child));
            let update = update(
                &readers(&|read| read == (node.name.as_str(), property.as_str())),
                &readers(&|read| read.0 == node.name),
            );
            change_arms.extend(quote! {
                (#index, #property) => {
                    #(self.__elwindui_bind_computed_owner(#children);)*
                    #update
                }
            });
        }
        if !matches!(node.kind, OwnerNodeKind::Nested { .. }) {
            roots.push(index);
        }
        if matches!(node.kind, OwnerNodeKind::Environment) {
            rebind_environment.insert(
                node.name.trim_start_matches("__env_").to_string(),
                quote! { self.__elwindui_bind_computed_owner(#index); },
            );
        }
    }

    let inherited: BTreeSet<&String> = reads
        .iter()
        .flat_map(|(_, reads)| &reads.inherited)
        .collect();
    let readers_of_base: Vec<&str> = reads
        .iter()
        .filter(|(_, reads)| !reads.inherited.is_empty())
        .map(|(name, _)| *name)
        .collect();
    let base_arms: TokenStream = inherited
        .iter()
        .map(|name| {
            let readers: Vec<&str> = reads
                .iter()
                .filter(|(_, reads)| reads.inherited.contains(*name))
                .map(|(reader, _)| *reader)
                .collect();
            let update = update(&readers, &readers_of_base);
            quote! { #name => { #update } }
        })
        .collect();
    let base_method = (!inherited.is_empty()).then(|| {
        quote! {
            #[doc(hidden)]
            fn __elwindui_computed_base_changed(&self, property: &'static str) {
                elwindui::core::reactive::computed_follows(
                    &self.__elwindui_computed_depth,
                    || match property { #base_arms _ => {} },
                );
            }
        }
    });
    let watch_base = (!inherited.is_empty()).then(|| {
        quote! {
            {
                let weak = elwindui::core::reactive::WiringOwner::downgrade_wiring(&this);
                let observation = elwindui::core::reactive::ItemObservation(&this.base);
                if let Some(subscription) = (&observation).observe_item(move |property| {
                    if let Some(this) = elwindui::core::reactive::WiringWeak::upgrade_wiring(&weak) {
                        this.__elwindui_computed_base_changed(property);
                    }
                }) {
                    this.__property_changed_subscriptions.borrow_mut().push(subscription);
                }
            }
        }
    });

    let count = graph.nodes.len();
    let watch_owners = (count > 0).then(|| {
        quote! {
            {
                let weak = elwindui::core::reactive::WiringOwner::downgrade_wiring(&this);
                let dispatch: std::rc::Rc<dyn Fn(usize, elwindui::core::reactive::OwnerSlotToken, &'static str)> =
                    std::rc::Rc::new(move |index, token, property| {
                        if let Some(this) = elwindui::core::reactive::WiringWeak::upgrade_wiring(&weak) {
                            if this.__elwindui_computed_slots[index].is_current(token) {
                                this.__elwindui_computed_owner_changed(index, property);
                            }
                        }
                    });
                *this.__elwindui_computed_dispatch.borrow_mut() = Some(dispatch);
                #(this.__elwindui_bind_computed_owner(#roots);)*
            }
        }
    });
    let owner_methods = (count > 0).then(|| {
        quote! {
            /// Observes the owner that a node of the `#[computed]` owner paths holds now.
            #[doc(hidden)]
            #[allow(clippy::redundant_clone)]
            fn __elwindui_bind_computed_owner(&self, index: usize) {
                #[allow(unused_imports)]
                use elwindui::core::reactive::{ObservableItem as _, PlainItem as _};
                let dispatch = self.__elwindui_computed_dispatch.borrow().clone();
                let Some(dispatch) = dispatch else { return; };
                let slot = &self.__elwindui_computed_slots[index];
                let changed = match index {
                    #bind_arms
                    _ => false,
                };
                if changed {
                    match index { #child_arms _ => {} }
                }
            }

            #[doc(hidden)]
            fn __elwindui_computed_owner_changed(&self, index: usize, property: &'static str) {
                match (index, property) { #change_arms _ => {} }
            }
        }
    });
    let (receiver, this_value) = if is_composed {
        (
            quote! { &self },
            quote! { let Some(this) = self.__elwindui_self_handle() else { return; }; },
        )
    } else {
        (
            quote! { self: &std::rc::Rc<Self> },
            quote! { let this = std::rc::Rc::clone(self); },
        )
    };
    let watched: Vec<&str> = reads.iter().map(|(name, _)| *name).collect();
    let recompute_watched = recompute(&watched);
    ComputedWatch {
        field_decls: quote! {
            __elwindui_computed_slots: [elwindui::core::reactive::OwnerSlot; #count],
            __elwindui_computed_dispatch: std::cell::RefCell<Option<std::rc::Rc<
                dyn Fn(usize, elwindui::core::reactive::OwnerSlotToken, &'static str),
            >>>,
            __elwindui_computed_depth: std::cell::Cell<usize>,
        },
        field_inits: quote! {
            __elwindui_computed_slots: std::array::from_fn(
                |_| elwindui::core::reactive::OwnerSlot::new(),
            ),
            __elwindui_computed_dispatch: std::cell::RefCell::new(None),
            __elwindui_computed_depth: std::cell::Cell::new(0),
        },
        methods: quote! {
            #[doc(hidden)]
            fn __elwindui_watch_computed(#receiver) {
                #[allow(unused_imports)]
                use elwindui::core::reactive::{ObservableItem as _, PlainItem as _};
                #this_value
                #watch_base
                #watch_owners
                #recompute_watched
            }

            #owner_methods
            #base_method
        },
        start: quote! { self.__elwindui_watch_computed(); },
        after_base_mount: recompute(&readers_of_base),
        unmount: quote! {
            let _ = self.__elwindui_computed_dispatch.borrow_mut().take();
            for slot in &self.__elwindui_computed_slots { slot.clear(); }
        },
        rebind_environment,
    }
}

/// The generated code of the `#[overrides] #[computed]` fields of a component, and of what lets a
/// derived one override its own.
#[derive(Default)]
pub(super) struct ComputedOverriding {
    pub(super) field_decls: TokenStream,
    pub(super) field_inits: TokenStream,
    pub(super) methods: TokenStream,
    /// Items beside the component: what rustc has to check.
    pub(super) checks: TokenStream,
    /// Run with `self` as soon as the component can be reached from its `Rc`.
    pub(super) attach: TokenStream,
    /// Run with `self` once the environment is known: whatever an override reads has its value.
    pub(super) refresh_overridden: TokenStream,
    /// The bodies of `EmbeddedViewSync`.
    pub(super) attach_as_base: TokenStream,
    pub(super) override_computed: TokenStream,
    pub(super) refresh_computed: TokenStream,
}

pub(super) struct Overriding<'a> {
    pub(super) own: &'a [&'a FieldDef],
    pub(super) overrides: &'a [&'a FieldDef],
    pub(super) field_names: &'a HashSet<&'a str>,
    pub(super) dependents: &'a ComputedDependents,
    pub(super) scope: &'a ComputedScope,
    pub(super) property_enum: &'a syn::Ident,
    pub(super) target: &'a syn::Ident,
    pub(super) is_composed: bool,
    pub(super) base_is_generated: bool,
}

pub(super) fn overriding(input: Overriding<'_>) -> ComputedOverriding {
    let Overriding {
        own,
        overrides,
        field_names,
        dependents,
        scope,
        property_enum,
        target,
        is_composed,
        base_is_generated,
    } = input;
    let this = format_ident!("self");
    let relay = quote! {
        #[allow(unused_imports)]
        use elwindui::core::reactive::{EmbeddedNotifyForward as _, EmbeddedNotifyIgnore as _};
    };
    let base = quote! { (&elwindui::core::reactive::EmbeddedNotify(&self.base)) };

    let mut methods = TokenStream::new();
    let mut checks = TokenStream::new();
    let mut install = TokenStream::new();
    let mut refresh = TokenStream::new();
    for field in overrides {
        let Some(Initializer::Expr(expr)) = &field.initializer else {
            continue;
        };
        let name = &field.name;
        let ident = format_ident!("{}", name);
        let ty: syn::Type = syn::parse_str(&field.ty).expect("field type must parse");
        let recompute = format_ident!("recompute_{}", name);
        let notify = format_ident!("__elwindui_notify_{}", name);
        let compute = format_ident!("__elwindui_override_{}", name);
        let (value, _) = rewrite(expr, field_names, Some(scope), Access::Getters(&this));
        methods.extend(quote! {
            #[doc(hidden)]
            fn #compute(&self) -> #ty {
                let value: #ty = #value;
                value
            }
            fn #recompute(&self) { #relay #base.refresh_computed(#name, false); }
            fn #notify(&self) { #relay #base.refresh_computed(#name, true); }
        });
        install.extend(quote! {
            {
                let weak = elwindui::core::reactive::WiringOwner::downgrade_wiring(&this);
                #base.override_computed(
                    #name,
                    std::rc::Rc::new(elwindui::core::reactive::ComputedOverride::<#ty>(Box::new(
                        move || {
                            elwindui::core::reactive::WiringWeak::upgrade_wiring(&weak)
                                .map(|this| this.#compute())
                        },
                    ))),
                );
            }
        });
        refresh.extend(quote! { self.#recompute(); });
        if let Some(shape) = &scope.base {
            checks.extend(quote! {
                #shape!(@check_computed_override #ident);
                const _: fn(&#target) -> #ty = |this| #shape!(@inherited_get this.base, #ident);
            });
        }
    }
    let reaches_base = is_composed && base_is_generated;
    if reaches_base {
        methods.extend(quote! {
            /// Gives the overrides of this level, and then those of each level below it, to the
            /// levels that declare the fields.
            #[doc(hidden)]
            fn __elwindui_attach_levels(&self) {
                #relay
                let Some(this) = self.__elwindui_self_handle() else { return; };
                #install
                #base.attach_as_base(elwindui::core::reactive::WiringOwner::downgrade_wiring(
                    &this.map(|level| &level.base),
                ));
                #refresh
            }
        });
    }
    let attach = reaches_base.then(|| quote! { self.__elwindui_attach_levels(); });

    let names = own.iter().map(|field| &field.name);
    let refresh_arms: TokenStream = own
        .iter()
        .map(|field| {
            let name = &field.name;
            let changed = dependents.following(&[name]);
            let recompute = dependents.recompute(&changed, &this);
            let notify = dependents.notify(&changed, property_enum, &this);
            quote! { #name => if notify { #notify } else { #recompute }, }
        })
        .collect();
    let (forward_override, forward_refresh) = if base_is_generated {
        (
            quote! { #relay #base.override_computed(name, compute); },
            quote! { #relay #base.refresh_computed(name, notify); },
        )
    } else {
        (quote! { let _ = compute; }, quote! { let _ = notify; })
    };
    let all_own: Vec<&str> = own.iter().map(|field| field.name.as_str()).collect();
    let recompute_all = dependents.recompute(&dependents.following(&all_own), &this);
    let declares = !own.is_empty();
    ComputedOverriding {
        field_decls: declares
            .then(|| {
                quote! { __elwindui_computed_overrides: elwindui::core::reactive::ComputedOverrides, }
            })
            .unwrap_or_default(),
        field_inits: declares
            .then(|| quote! { __elwindui_computed_overrides: ::std::default::Default::default(), })
            .unwrap_or_default(),
        methods,
        checks,
        refresh_overridden: declares
            .then(|| {
                quote! {
                    if !self.__elwindui_computed_overrides.is_empty() { #recompute_all }
                }
            })
            .unwrap_or_default(),
        attach_as_base: if is_composed {
            quote! {
                *self.__elwindui_embedded_self.borrow_mut() = Some(handle);
                #attach
            }
        } else {
            quote! { let _ = handle; }
        },
        attach: attach.unwrap_or_default(),
        override_computed: if declares {
            quote! {
                match name {
                    #(#names)|* => self.__elwindui_computed_overrides.install(name, compute),
                    _ => { #forward_override }
                }
            }
        } else {
            quote! { let _ = name; #forward_override }
        },
        refresh_computed: quote! {
            match name {
                #refresh_arms
                _ => { #forward_refresh }
            }
        },
    }
}

/// The `#[computed]` rules of `docs/specs/dsl_spec.md` §13 that one item decides. `derived` are its
/// `#[computed]` fields and overrides; `scope` is `None` for a viewmodel or a store.
pub(crate) fn rule_errors(
    item: &str,
    fields: &[FieldDef],
    overrides: &[FieldDef],
    inherited_bindables: Option<HashSet<String>>,
    subscribes: bool,
) -> Vec<String> {
    let names: HashSet<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    // Which macro resolves an inherited name makes no difference to what is read.
    let scope = inherited_bindables.map(|bindables| {
        ComputedScope::new(fields, overrides, bindables, Some(quote! { inherited }))
    });
    let derived: Vec<(&str, Reads)> = fields
        .iter()
        .filter(|field| field.kind == FieldKind::Computed)
        .chain(overrides)
        .filter_map(|field| match &field.initializer {
            Some(Initializer::Expr(expr)) => {
                Some((field.name.as_str(), reads(expr, &names, scope.as_ref())))
            }
            _ => None,
        })
        .collect();

    let mut errors = Vec::new();
    for (name, reads) in &derived {
        for call in &reads.owner_calls {
            errors.push(format!(
                "{item}.{name}: `{call}()` calls a method of an owner, whose value `#[computed]` \
                 cannot follow; read the property as `{call}`"
            ));
        }
        for owner in &reads.owner_aliases {
            errors.push(format!(
                "{item}.{name}: `let` gives the owner `{owner}` another name, through which \
                 `#[computed]` cannot follow its values; read its properties as `{owner}.property`"
            ));
        }
        if let Some(path) = reads.paths.first().filter(|_| !subscribes) {
            errors.push(format!(
                "{item}.{name}: `#[computed]` reads `{}`, but `{item}` has no view, so nothing \
                 follows the changes of that owner",
                path.display()
            ));
        }
    }
    if let Some(cycle) = cycle(&derived) {
        errors.push(format!(
            "{item}: `#[computed]` fields read each other: {}",
            cycle.join(" -> ")
        ));
    }
    errors
}

/// The names along the first cycle, which starts and ends with the same one.
fn cycle(derived: &[(&str, Reads)]) -> Option<Vec<String>> {
    fn visit(
        index: usize,
        derived: &[(&str, Reads)],
        path: &mut Vec<usize>,
        done: &mut [bool],
    ) -> bool {
        if let Some(start) = path.iter().position(|visited| *visited == index) {
            path.drain(..start);
            path.push(index);
            return true;
        }
        if done[index] {
            return false;
        }
        path.push(index);
        for (next, (name, _)) in derived.iter().enumerate() {
            if derived[index].1.fields.contains(*name) && visit(next, derived, path, done) {
                return true;
            }
        }
        path.pop();
        done[index] = true;
        false
    }
    let mut done = vec![false; derived.len()];
    (0..derived.len()).find_map(|index| {
        let mut path = Vec::new();
        visit(index, derived, &mut path, &mut done).then(|| {
            path.iter()
                .map(|index| derived[*index].0.to_string())
                .collect()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computed(name: &str, expr: &str) -> FieldDef {
        FieldDef {
            kind: FieldKind::Computed,
            initializer: Some(Initializer::Expr(syn::parse_str(expr).unwrap())),
            ..field(name, "i32")
        }
    }

    fn field(name: &str, ty: &str) -> FieldDef {
        FieldDef {
            name: name.to_string(),
            ty: ty.to_string(),
            kind: FieldKind::Prop,
            attrs: Vec::new(),
            initializer: None,
        }
    }

    #[test]
    fn a_cycle_names_its_fields() {
        let fields = [
            computed("a", "b + 1"),
            computed("b", "c + 1"),
            computed("c", "format!(\"{b}\").len() as i32"),
        ];
        let errors = rule_errors("V", &fields, &[], None, true);
        assert_eq!(
            errors,
            ["V: `#[computed]` fields read each other: b -> c -> b"]
        );
        let fields = [computed("a", "a + 1")];
        assert_eq!(rule_errors("V", &fields, &[], None, true).len(), 1);
        // A local of the same name is no field.
        let fields = [computed("a", "{ let a = 1; a }"), computed("b", "a + a")];
        assert!(rule_errors("V", &fields, &[], None, true).is_empty());
        // An override and an own field may read each other, too.
        let (own, overrides) = ([computed("a", "d")], [computed("d", "a")]);
        assert_eq!(
            rule_errors("V", &own, &overrides, Some(HashSet::new()), true).len(),
            1
        );
    }

    #[test]
    fn a_getter_call_of_an_owner_is_reported() {
        let mut vm = field("vm", "std::rc::Rc<Model>");
        vm.attrs.push(Attr::Bindable);
        let check = |expr: &str, subscribes| {
            let fields = [vm.clone(), computed("a", expr)];
            rule_errors("V", &fields, &[], Some(HashSet::new()), subscribes)
        };
        assert!(check("vm.count() * 2", true)[0].contains("read the property as `vm.count`"));
        assert!(check("format!(\"{}\", vm.count())", true).len() == 1);
        for fine in [
            "vm.count * 2",
            "total(vm.clone())",
            "vm.items.len()",
            "vm.find(3)",
            "items.iter().map(|vm| vm.count()).sum()",
        ] {
            assert!(check(fine, true).is_empty(), "{fine}");
        }
        assert!(check("vm.count * 2", false)[0].contains("has no view"));
    }
}
