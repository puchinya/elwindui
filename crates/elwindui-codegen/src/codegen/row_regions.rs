//! Issue #468: `if` / `match` / `if let` (and a `for` among them) inside a `for` row.
//!
//! A row, like an arm inside it, is built as a unit: its elements, their observers, and the regions
//! among them (`emit_row_body`). A region only keeps what is selected (`RowBranch`, `RowList`); the
//! `DynamicChildSlot` that places the row writes the result into the host, which the region asks
//! for through a `RegionUpdater`. So a change rebuilds one arm and touches neither the rest of the
//! row nor another row (`docs/design/tools/codegen_design.md`).

use super::*;

/// An `if`/`match` in a row. Its arms are emitted when it is planned.
#[derive(Clone)]
pub(crate) struct RowBranchPlan {
    pub(crate) subject: ViewExpr,
    is_if: bool,
    arms: Vec<RowArm>,
    /// Whether every arm is exactly one element, as a single content needs.
    single: bool,
}

#[derive(Clone)]
struct RowArm {
    pattern: TokenStream,
    binding: Option<String>,
    /// An expression: the `DynamicChild` the arm builds.
    body: TokenStream,
}

/// A region directly among the elements of a row or an arm.
struct DirectRegion {
    storage: syn::Ident,
    subject: ViewExpr,
    kind: DirectRegionKind,
}

enum DirectRegionKind {
    Branch(RowBranchPlan),
    Rows {
        renderer: TokenStream,
        rc_identity: bool,
    },
}

pub(super) fn is_region(entry: &ChildEntry) -> bool {
    matches!(
        entry,
        ChildEntry::If { .. } | ChildEntry::Match { .. } | ChildEntry::For { .. }
    )
}

fn is_environment_scope(element: &ElementNode) -> bool {
    element.type_path == "EnvironmentScope"
}

/// Whether the number of elements of a row with these entries can change.
pub(super) fn has_direct_region(entries: &[ChildEntry]) -> bool {
    entries.iter().any(|entry| match entry {
        ChildEntry::Literal(element) => {
            is_environment_scope(element) && has_direct_region(&element.children)
        }
        ChildEntry::Ref(_) => false,
        _ => true,
    })
}

/// The number of elements of a row without direct regions.
pub(super) fn children_per_item(entries: &[ChildEntry]) -> usize {
    entries
        .iter()
        .map(|entry| match entry {
            ChildEntry::Literal(element) if is_environment_scope(element) => {
                children_per_item(&element.children)
            }
            _ => 1,
        })
        .sum()
}

/// The entries of a row for a lazy host, which has to know the number of its rows without building
/// them: a region gets an element of its own, whatever it shows.
pub(super) fn lazy_host_entries(entries: &[ChildEntry]) -> Vec<ChildEntry> {
    entries
        .iter()
        .map(|entry| match entry {
            ChildEntry::Literal(element) if is_environment_scope(element) => {
                let mut scope = element.clone();
                scope.children = lazy_host_entries(&element.children);
                ChildEntry::Literal(scope)
            }
            region if is_region(region) => ChildEntry::Literal(ElementNode {
                type_path: "VerticalLayout".to_string(),
                modifiers: Vec::new(),
                attributes: Vec::new(),
                attached: Vec::new(),
                attribute_shortcuts: Vec::new(),
                children: vec![region.clone()],
            }),
            other => other.clone(),
        })
        .collect()
}

fn trimmed(binding: &syn::Ident) -> String {
    binding.to_string().trim_start_matches('_').to_string()
}

pub(super) fn storage_ident(binding: &syn::Ident) -> syn::Ident {
    format_ident!("__elwindui_row_region_{}", trimmed(binding))
}

/// The `RegionUpdater` what is inside the region `binding` uses.
pub(super) fn updater_ident(binding: &syn::Ident) -> syn::Ident {
    format_ident!("__elwindui_region_updater_{}", trimmed(binding))
}

fn updater_owner_ident(updater: &syn::Ident) -> syn::Ident {
    format_ident!("{}_owner", updater)
}

/// Declares `updater`, which does nothing until `set_updater`.
fn declare_updater(updater: &syn::Ident) -> TokenStream {
    let owner = updater_owner_ident(updater);
    quote! {
        let #owner = elwindui::core::reactive::RegionUpdateOwner::default();
        let #updater = #owner.updater();
    }
}

/// The row that owns the region keeps its updater.
fn set_updater(updater: &syn::Ident, view: TokenStream, action: TokenStream) -> TokenStream {
    let owner = updater_owner_ident(updater);
    quote! {
        #owner.set(#view, #action);
        __dynamic_item_subscriptions
            .push(elwindui::core::reactive::Subscription::new(move || drop(#owner)));
    }
}

/// For a row of a view's own `for`: its regions ask the view to update its regions. The first part
/// goes before the row's elements, the second after `__dynamic_item_subscriptions`.
pub(super) fn view_region_updater(
    updater: &syn::Ident,
    ctx: &ViewCtx,
) -> (TokenStream, TokenStream) {
    let (view, action) = if let Some(cell) = ctx.template_refresh_cell() {
        let capture = ctx.refresh_capture();
        let refresh = ctx.refresh_statement();
        (
            quote! { std::rc::Rc::as_ptr(&#cell) as *const () as usize },
            quote! {{
                #capture
                let update: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(move || { #refresh });
                update
            }},
        )
    } else {
        (
            quote! { self as *const Self as *const () as usize },
            emit_row_update(&ctx.refresh_call(quote! { self }), ctx, &[], &[]),
        )
    };
    (
        declare_updater(updater),
        set_updater(
            updater,
            quote! { ::core::option::Option::Some(#view) },
            action,
        ),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_row_branch(
    entry: &ChildEntry,
    parent_type_path: &str,
    ctx: &ViewCtx,
    from: &Module,
    table: &SymbolTable,
    item_trait: &ItemTraitTokens,
    environment_scope: Option<&syn::Ident>,
) -> RowBranchPlan {
    let body = |entries: &[ChildEntry], ctx: &ViewCtx| {
        let body = emit_row_body(
            entries,
            parent_type_path,
            ctx,
            from,
            table,
            item_trait,
            environment_scope,
            &TokenStream::new(),
        );
        quote! {{ #body }}
    };
    let single = dynamic_entry_is_one_element(entry);
    match entry {
        ChildEntry::If {
            condition,
            then_branch,
            else_branch,
        } => RowBranchPlan {
            subject: condition.clone(),
            is_if: true,
            arms: [then_branch, else_branch]
                .into_iter()
                .map(|branch| RowArm {
                    pattern: TokenStream::new(),
                    binding: None,
                    body: body(branch, ctx),
                })
                .collect(),
            single,
        },
        ChildEntry::Match { value, arms } => RowBranchPlan {
            subject: value.clone(),
            is_if: false,
            arms: arms
                .iter()
                .map(|arm| {
                    let pattern =
                        syn::parse::Parser::parse_str(syn::Pat::parse_single, &arm.pattern)
                            .unwrap_or_else(|error| {
                                panic!("invalid match pattern `{}`: {error}", arm.pattern)
                            });
                    let binding = arm_pattern_binding(&arm.pattern);
                    let body = body(&arm.body, &ctx.with_row_arm(binding.as_deref()));
                    RowArm {
                        pattern: quote! { #pattern },
                        binding,
                        body,
                    }
                })
                .collect(),
            single,
        },
        _ => unreachable!("only an `if` or a `match` is a branch"),
    }
}

fn dynamic_entry_is_one_element(entry: &ChildEntry) -> bool {
    let is_one = |entries: &[ChildEntry]| match entries {
        [ChildEntry::Literal(element)] if is_environment_scope(element) => {
            matches!(element.children.as_slice(), [child] if dynamic_entry_is_one_element(child))
        }
        [only] => dynamic_entry_is_one_element(only),
        _ => false,
    };
    match entry {
        ChildEntry::Literal(_) | ChildEntry::Ref(_) => true,
        ChildEntry::If {
            then_branch,
            else_branch,
            ..
        } => is_one(then_branch) && is_one(else_branch),
        ChildEntry::Match { arms, .. } => arms
            .iter()
            .all(|arm| arm.pattern == GONE_RECEIVER_PATTERN || is_one(&arm.body)),
        ChildEntry::For { .. } => false,
    }
}

impl RowBranchPlan {
    /// A `bool` expression: selects the arm for the current subject in `storage`, and tells whether
    /// the arm was built.
    fn select(&self, storage: &syn::Ident, ctx: &ViewCtx) -> TokenStream {
        let subject = emit_match_subject(
            &self.subject,
            ctx,
            &EmitMode::WithSelf(ctx.semantic_receiver()),
        );
        let arm = |index: usize| {
            let arm = &self.arms[index];
            let body = &arm.body;
            let Some(name) = &arm.binding else {
                return quote! {
                    #storage.select(#index, elwindui::core::ui::BranchKey::Arm, || #body)
                };
            };
            let name = format_ident!("{name}");
            let shared = row_item_ident(&name.to_string());
            quote! {{
                let __elwindui_arm_value = std::rc::Rc::new(#name);
                let __elwindui_arm_key = {
                    #[allow(unused_imports)]
                    use elwindui::core::ui::{PlainBranchValue as _, RcBranchValue as _};
                    (&elwindui::core::ui::BranchValue(&__elwindui_arm_value)).branch_key()
                };
                #storage.select(#index, __elwindui_arm_key, || {
                    #[allow(unused_variables)]
                    let #shared = &__elwindui_arm_value;
                    #[allow(unused_variables)]
                    let #name = &**#shared;
                    #body
                })
            }}
        };
        if self.is_if {
            let (then, otherwise) = (arm(0), arm(1));
            return quote! { if #subject { #then } else { #otherwise } };
        }
        let arms = self.arms.iter().enumerate().map(|(index, planned)| {
            let pattern = &planned.pattern;
            let arm = arm(index);
            quote! { #pattern => #arm, }
        });
        quote! { match #subject { #(#arms)* } }
    }

    fn mentions(&self, name: &str) -> bool {
        self.arms.iter().any(|arm| contains_ident(&arm.body, name))
    }
}

/// The value a single content takes: the selected arm's element.
pub(super) fn emit_single_branch_value(
    branch: &RowBranchPlan,
    binding: &syn::Ident,
    ctx: &ViewCtx,
) -> TokenStream {
    if !branch.single {
        return quote! {{
            compile_error!("a dynamic branch cannot be empty for scalar content");
            unreachable!()
        }};
    }
    let storage = storage_ident(binding);
    let select = branch.select(&storage, ctx);
    let exit = unbound_binding_exit();
    quote! {{
        #select;
        match #storage.first_child() {
            ::core::option::Option::Some(child) => child,
            ::core::option::Option::None => #exit
        }
    }}
}

/// Whether the region `binding` of a row's element selected another arm, in `if #.. {}` of the
/// statement that writes the element's content (`emit_branch_select`).
fn branch_changed_ident() -> syn::Ident {
    format_ident!("__elwindui_branch_changed")
}

/// Selects the arm of the region `binding`, ahead of the statement that writes it into its host.
/// The statement exists twice for a host whose content shape is not known here, the arms do not.
pub(super) fn emit_branch_select(
    branch: &RowBranchPlan,
    binding: &syn::Ident,
    ctx: &ViewCtx,
) -> TokenStream {
    let changed = branch_changed_ident();
    let select = branch.select(&storage_ident(binding), ctx);
    quote! { let #changed = #select; }
}

/// Writes the selected arm as a single content, where `set` stores an element in it.
pub(super) fn emit_single_branch_refresh(
    branch: &RowBranchPlan,
    binding: &syn::Ident,
    set: impl FnOnce(TokenStream) -> TokenStream,
) -> TokenStream {
    if !branch.single {
        return quote! {
            compile_error!("a dynamic branch cannot be empty for scalar content");
        };
    }
    let changed = branch_changed_ident();
    let write = emit_single_content_write(&storage_ident(binding), set);
    quote! { if #changed { #write } }
}

/// Writes the element that the branch `storage` shows as a single content.
pub(super) fn emit_single_content_write(
    storage: &syn::Ident,
    set: impl FnOnce(TokenStream) -> TokenStream,
) -> TokenStream {
    let child = format_ident!("__elwindui_only_child");
    let set = set(quote! { std::rc::Rc::clone(&#child) });
    quote! {
        if let ::core::option::Option::Some(#child) = #storage.first_child() {
            #set
            #storage.written(&#child);
        }
    }
}

/// Writes the selected arm into `slot`'s range of a collection content.
pub(super) fn emit_branch_refresh(
    binding: &syn::Ident,
    slot: &TokenStream,
    host: &TokenStream,
    start: &TokenStream,
) -> TokenStream {
    let storage = storage_ident(binding);
    let changed = branch_changed_ident();
    quote! { if #changed { #slot.show_branch(#host, #start, &#storage); } }
}

/// What the regions of a row's elements need before the elements are built: the storage of each
/// `if`/`match`, and the updaters their content uses.
pub(super) fn emit_region_storage(
    node: &PlannedNode,
    item_trait: impl FnOnce() -> TokenStream,
) -> TokenStream {
    let updater = updater_ident(&node.binding);
    let uses_updater = uses_updater(node);
    let declare = uses_updater.then(|| declare_updater(&updater));
    let storage = matches!(node.dynamic, Some(DynamicPlan::RowBranch(_))).then(|| {
        let storage = storage_ident(&node.binding);
        let item_trait = item_trait();
        quote! {
            let #storage =
                std::rc::Rc::new(elwindui::core::ui::RowBranch::<#item_trait>::default());
        }
    });
    quote! { #storage #declare }
}

fn uses_updater(node: &PlannedNode) -> bool {
    let updater = updater_ident(&node.binding).to_string();
    match &node.dynamic {
        Some(DynamicPlan::For { renderer, .. }) => contains_ident(renderer, &updater),
        Some(DynamicPlan::RowBranch(branch)) => branch.mentions(&updater),
        _ => false,
    }
}

/// The names of the region `node` that a stored callback may use.
pub(super) fn region_locals(node: &PlannedNode) -> Vec<syn::Ident> {
    let storage = matches!(node.dynamic, Some(DynamicPlan::RowBranch(_)))
        .then(|| storage_ident(&node.binding));
    let updater = uses_updater(node).then(|| updater_ident(&node.binding));
    storage.into_iter().chain(updater).collect()
}

/// Lets what is inside the region `node` of a row's element write its changes into the host.
pub(super) fn emit_region_update(
    node: &PlannedNode,
    locals: &[syn::Ident],
    weak_nodes: &[syn::Ident],
    ctx: &ViewCtx,
    write: impl FnOnce(&PlannedNode) -> TokenStream,
) -> TokenStream {
    if !uses_updater(node) {
        return TokenStream::new();
    }
    let mut written = node.clone();
    written.dynamic = Some(DynamicPlan::Written {
        branch: matches!(node.dynamic, Some(DynamicPlan::RowBranch(_)))
            .then(|| storage_ident(&node.binding)),
    });
    let action = emit_row_update(&write(&written), ctx, locals, weak_nodes);
    set_updater(
        &updater_ident(&node.binding),
        quote! { ::core::option::Option::None },
        action,
    )
}

/// Whether `entries` have an element that may run application code while it is built.
fn builds_components(entries: &[ChildEntry], from: &Module, table: &SymbolTable) -> bool {
    let element = |node: &ElementNode| {
        let info = table.resolve(from, &node.type_path);
        let is_builtin = is_environment_scope(node)
            || matches!(
                dsl_type_origin(&node.type_path, info),
                DslTypeOrigin::Builtin
            );
        !is_builtin
            || builds_components(&node.children, from, table)
            || node
                .attributes
                .iter()
                .any(|attribute| matches!(attribute.value, ViewExpr::Element(_)))
    };
    entries.iter().any(|entry| match entry {
        ChildEntry::Literal(node) => element(node),
        ChildEntry::If {
            then_branch,
            else_branch,
            ..
        } => {
            builds_components(then_branch, from, table)
                || builds_components(else_branch, from, table)
        }
        ChildEntry::Match { arms, .. } => arms
            .iter()
            .any(|arm| builds_components(&arm.body, from, table)),
        ChildEntry::For { body, .. } => builds_components(body, from, table),
        ChildEntry::Ref(_) => false,
    })
}

/// The statements that build one row, or one arm inside a row, ending in its `DynamicChild`. `ctx`
/// has the items in scope, and `set_up` runs once the elements exist.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_row_body(
    body: &[ChildEntry],
    parent_type_path: &str,
    ctx: &ViewCtx,
    from: &Module,
    table: &SymbolTable,
    item_trait: &ItemTraitTokens,
    environment_scope: Option<&syn::Ident>,
    set_up: &TokenStream,
) -> TokenStream {
    let ctx = &ViewCtx {
        row_builds_components: builds_components(body, from, table),
        ..ctx.clone()
    };
    let mut plan = Vec::new();
    let mut contents = Vec::new();
    let mut regions = Vec::new();
    plan_row_contents(
        body,
        parent_type_path,
        ctx,
        from,
        table,
        item_trait,
        environment_scope,
        &mut plan,
        &mut contents,
        &mut regions,
    );
    // The names an observer of this row may have to keep: everything below that is a local of the
    // row rather than of the view.
    let mut row_locals: Vec<syn::Ident> = environment_scope.cloned().into_iter().collect();
    row_locals.extend(
        plan.iter()
            .filter(|node| node.type_path == ENVIRONMENT_SCOPE_MARKER)
            .map(|node| node.binding.clone()),
    );
    let mut construct = TokenStream::new();
    for planned in &plan {
        if planned.dynamic.is_none() {
            emit_construction(planned, ctx, from, table, &mut construct, &plan);
            if planned.type_path != ENVIRONMENT_SCOPE_MARKER {
                let binding = &planned.binding;
                construct.extend(quote! {
                    __elwindui_row_elements
                        .add((&elwindui::core::ui::UnplacedElement(&#binding)).element());
                });
            }
        }
    }
    let slots = emit_renderer_local_dynamic_slot_declarations(&plan, from, table);
    let wiring = emit_for_item_wiring(&plan, ctx, from, table);
    let (observe_regions, refreshes, region_subscriptions) =
        emit_renderer_local_dynamic_regions(&plan, &row_locals, ctx, from, table);
    let subscriptions = ctx
        .rows
        .last()
        .filter(|row| row.rc)
        .map(|row| emit_for_item_subscriptions(&plan, &row.name, ctx, from, table));
    let (observe_outside, outside_subscriptions) =
        emit_row_outside_observers(&plan, &row_locals, ctx, from, table);
    let mut observe_brushes = TokenStream::new();
    let brush_subscriptions = emit_semantic_brush_observers(
        &plan,
        &[],
        &row_locals,
        ctx,
        from,
        table,
        &quote! { __dynamic_item_subscriptions },
        ctx.row_builds_components.then_some(&mut observe_brushes),
    );
    let (direct_storage, observe_direct, direct_build) =
        emit_direct_regions(&regions, &row_locals, ctx, item_trait);
    let transition = plan.iter().find_map(|node| {
        node.modifiers.iter().find_map(|modifier| match modifier {
            ViewModifier::Transition { transition, .. } => Some(transition),
            ViewModifier::Animation { .. } => None,
        })
    });
    let transition = transition.map(|transition| {
        let transition = emit_expr(
            transition,
            ctx,
            &EmitMode::WithSelf(ctx.semantic_receiver()),
        );
        quote! { .with_transition(#transition) }
    });
    let contents_are_elements = contents.iter().all(|content| !content.is_region);
    let children = contents.iter().map(|content| &content.value);
    let dynamic_item = if contents_are_elements {
        quote! {
            elwindui::core::ui::DynamicChild::with_children(
                vec![#(#children),*],
                __dynamic_item_subscriptions,
            )
            .of_row(__elwindui_row_elements) #transition
        }
    } else {
        let children = contents.iter().map(|content| {
            let value = &content.value;
            if content.is_region {
                quote! { #value }
            } else {
                quote! { elwindui::core::ui::RowContent::Child(#value) }
            }
        });
        quote! {
            elwindui::core::ui::DynamicChild::with_contents(
                vec![#(#children),*],
                __dynamic_item_subscriptions,
            )
            .of_row(__elwindui_row_elements) #transition
        }
    };
    quote! {
        #[allow(unused_imports)]
        use elwindui::core::ui::{UnplacedOther as _, UnplacedUi as _};
        #[allow(unused_mut)]
        let mut __elwindui_row_elements = elwindui::core::ui::UnplacedElements::default();
        #[allow(unused_mut)]
        let mut __dynamic_item_subscriptions: Vec<elwindui::core::reactive::Subscription> =
            Vec::new();
        #observe_regions
        #observe_direct
        #observe_outside
        #observe_brushes
        #slots
        #direct_storage
        #construct
        #refreshes
        #wiring
        #direct_build
        #set_up
        #region_subscriptions
        #subscriptions
        #outside_subscriptions
        #brush_subscriptions
        #dynamic_item
    }
}

/// One part of a row's `DynamicChild`.
struct PlannedContent {
    value: TokenStream,
    is_region: bool,
}

#[allow(clippy::too_many_arguments)]
fn plan_row_contents(
    entries: &[ChildEntry],
    parent_type_path: &str,
    ctx: &ViewCtx,
    from: &Module,
    table: &SymbolTable,
    item_trait: &ItemTraitTokens,
    environment_scope: Option<&syn::Ident>,
    plan: &mut Vec<PlannedNode>,
    contents: &mut Vec<PlannedContent>,
    regions: &mut Vec<DirectRegion>,
) {
    for entry in entries {
        match entry {
            ChildEntry::Literal(element) if is_environment_scope(element) => {
                let scope = plan_environment_scope(element, ctx, plan, environment_scope);
                plan_row_contents(
                    &element.children,
                    parent_type_path,
                    ctx,
                    from,
                    table,
                    item_trait,
                    Some(&scope),
                    plan,
                    contents,
                    regions,
                );
            }
            ChildEntry::Literal(element) => {
                let (binding, ty) = plan_element_in_scope(
                    element,
                    ctx,
                    from,
                    table,
                    plan,
                    true,
                    &HashMap::new(),
                    environment_scope,
                );
                contents.push(PlannedContent {
                    value: dynamic_child_binding(quote! { #binding }, &ty, item_trait, from, table),
                    is_region: false,
                });
            }
            ChildEntry::Ref(name) => panic!(
                "`{name}`: an element declared with `let` cannot be repeated by a `for`; write the element itself in the row"
            ),
            ChildEntry::If { .. } | ChildEntry::Match { .. } => {
                let index = ctx.next_binding_index();
                let storage = format_ident!("__elwindui_row_region_{index}");
                let branch = plan_row_branch(
                    entry,
                    parent_type_path,
                    ctx,
                    from,
                    table,
                    item_trait,
                    environment_scope,
                );
                contents.push(PlannedContent {
                    value: quote! {
                        elwindui::core::ui::RowContent::Branch(std::rc::Rc::clone(&#storage))
                    },
                    is_region: true,
                });
                regions.push(DirectRegion {
                    storage,
                    subject: branch.subject.clone(),
                    kind: DirectRegionKind::Branch(branch),
                });
            }
            ChildEntry::For {
                binding,
                collection,
                body,
            } => {
                let index = ctx.next_binding_index();
                let storage = format_ident!("__elwindui_row_region_{index}");
                let (renderer, rc_identity) = plan_rows(
                    binding,
                    collection,
                    body,
                    parent_type_path,
                    ctx,
                    from,
                    table,
                    item_trait,
                    environment_scope,
                );
                contents.push(PlannedContent {
                    value: quote! {
                        elwindui::core::ui::RowContent::Rows(std::rc::Rc::clone(&#storage))
                    },
                    is_region: true,
                });
                regions.push(DirectRegion {
                    storage,
                    subject: collection.clone(),
                    kind: DirectRegionKind::Rows {
                        renderer,
                        rc_identity,
                    },
                });
            }
        }
    }
}

/// The renderer of a `for`, and whether its items have `Rc` identity.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_rows(
    binding: &str,
    collection: &ViewExpr,
    body: &[ChildEntry],
    parent_type_path: &str,
    ctx: &ViewCtx,
    from: &Module,
    table: &SymbolTable,
    item_trait: &ItemTraitTokens,
    environment_scope: Option<&syn::Ident>,
) -> (TokenStream, bool) {
    let resolution = ctx.resolve_collection(collection, from, table).ok();
    let rc_identity = collection_uses_rc_identity(resolution.as_ref(), body, binding, from, table);
    let renderer = emit_for_renderer(
        binding,
        body,
        parent_type_path,
        ctx,
        from,
        table,
        item_trait,
        resolution
            .as_ref()
            .and_then(|resolved| resolved.collection_item_type()),
        rc_identity,
        environment_scope,
    );
    (renderer, rc_identity)
}

/// The storage, the observers and the first content of the regions directly in a row or an arm.
fn emit_direct_regions(
    regions: &[DirectRegion],
    row_locals: &[syn::Ident],
    ctx: &ViewCtx,
    item_trait: &ItemTraitTokens,
) -> (TokenStream, TokenStream, TokenStream) {
    let mut storages = TokenStream::new();
    let mut builds = TokenStream::new();
    let mut subscriptions = TokenStream::new();
    let update = format_ident!("__elwindui_region_update");
    for region in regions {
        let storage = &region.storage;
        let observers = emit_row_subscriptions(&region.subject, &update, ctx);
        let updater = ctx
            .region_updater
            .as_ref()
            .expect("a row with a region has an updater");
        let (storage_type, change) = match &region.kind {
            DirectRegionKind::Branch(branch) => {
                let select = branch.select(storage, ctx);
                (
                    quote! { RowBranch },
                    quote! { if #select { #updater.run(); } },
                )
            }
            DirectRegionKind::Rows {
                renderer,
                rc_identity,
            } => {
                let collection = emit_match_subject(
                    &region.subject,
                    ctx,
                    &EmitMode::WithSelf(ctx.semantic_receiver()),
                );
                let set = if *rc_identity {
                    quote! { #storage.set_rc_items(&(#collection), #renderer); }
                } else {
                    quote! { #storage.set_items(#collection, #renderer); }
                };
                (quote! { RowList }, quote! { #set #updater.run(); })
            }
        };
        storages.extend(quote! {
            let #storage =
                std::rc::Rc::new(elwindui::core::ui::#storage_type::<#item_trait>::default());
        });
        // The first content is built before the updater is set, so nothing is written yet.
        if observers.is_empty() {
            builds.extend(quote! { { #change } });
            continue;
        }
        let locals: Vec<syn::Ident> = row_locals.iter().chain([storage]).cloned().collect();
        let action = emit_row_update(&change, ctx, &locals, &[]);
        let own_update = format_ident!("{}_update", storage);
        subscriptions.extend(emit_row_update_observers(&own_update, &observers, &update));
        builds.extend(quote! { #own_update.start(#action); });
    }
    (storages, subscriptions, builds)
}

/// An item of a row is a reference to it. An expression compares it, or uses it as a condition,
/// like the value it stands for: `m == picked`, `if flag && ready`.
pub(super) fn compare_items_by_value(value: &syn::Expr, ctx: &ViewCtx) -> syn::Expr {
    struct Items<'a>(&'a [RowItem]);
    impl Items<'_> {
        fn deref(&self, value: &mut syn::Expr) {
            match value {
                syn::Expr::Paren(paren) => self.deref(&mut paren.expr),
                syn::Expr::Group(group) => self.deref(&mut group.expr),
                syn::Expr::Path(path) => {
                    let is_item = path
                        .path
                        .get_ident()
                        .is_some_and(|name| self.0.iter().any(|row| name == row.name.as_str()));
                    if is_item {
                        *value = syn::parse_quote! { (*#path) };
                    }
                }
                _ => {}
            }
        }
    }
    impl syn::visit_mut::VisitMut for Items<'_> {
        fn visit_expr_binary_mut(&mut self, binary: &mut syn::ExprBinary) {
            syn::visit_mut::visit_expr_binary_mut(self, binary);
            use syn::BinOp;
            let is_reference = |operand: &syn::Expr| matches!(operand, syn::Expr::Reference(_));
            let applies = match binary.op {
                BinOp::And(_) | BinOp::Or(_) => true,
                BinOp::Eq(_)
                | BinOp::Ne(_)
                | BinOp::Lt(_)
                | BinOp::Le(_)
                | BinOp::Gt(_)
                | BinOp::Ge(_) => !is_reference(&binary.left) && !is_reference(&binary.right),
                _ => false,
            };
            if applies {
                self.deref(&mut binary.left);
                self.deref(&mut binary.right);
            }
        }

        fn visit_expr_if_mut(&mut self, branch: &mut syn::ExprIf) {
            syn::visit_mut::visit_expr_if_mut(self, branch);
            self.deref(&mut branch.cond);
        }

        // The arguments of a standard macro are values like any other.
        fn visit_macro_mut(&mut self, call: &mut syn::Macro) {
            if let Some(mut arguments) = crate::std_macros::arguments(call) {
                for argument in &mut arguments {
                    self.visit_expr_mut(argument);
                }
                call.tokens = quote! { #(#arguments),* };
            }
        }

        // A closure is ordinary Rust, with names of its own.
        fn visit_expr_closure_mut(&mut self, _: &mut syn::ExprClosure) {}
    }
    let mut value = value.clone();
    if !ctx.rows.is_empty() {
        syn::visit_mut::VisitMut::visit_expr_mut(&mut Items(&ctx.rows), &mut value);
    }
    value
}
