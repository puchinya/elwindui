//! Child-storage collections: the Visual tree's own [`UIElementVisualCollection`], the
//! `Panel.Children`-style [`UIElementCollection`], the generic [`ListExt`] shape non-`UIElement`
//! lists (`Menu::items`, `MenuBar::items`) implement, and the [`ChildList`]/[`DynamicChildSlot`]/
//! [`DynamicChild`] machinery the generated `if`/`for` view code drives.

use super::*;
use std::collections::{HashMap, HashSet, VecDeque};

/// The Visual tree's actual child storage (the low-level
/// counterpart to `Panel.Children`'s `UIElementCollection` below) — a plain, runtime-mutable
/// `add`/`insert`/`remove`/`remove_at`/`clear` collection. `UIElement::visual_children` holds
/// one of these directly; `UIElement::visual_children()` (the default trait method) just reads it.
/// Every mutation owns Visual-parent wiring and invalidates its owner. `owner` is set once, at
/// construction (from `__self_weak` — see `UIElement::construct`), and never changes afterward: no
/// two-stage bind-after-`Rc::new` step is needed anymore.
#[derive(Clone)]
pub struct UIElementVisualCollection {
    storage: Rc<RefCell<Vec<Rc<dyn UIElementExt>>>>,
    exiting: Rc<RefCell<Vec<Rc<dyn UIElementExt>>>>,
    /// Stable painter order containing both active and exiting entries. Exiting children retain
    /// their former slot; a replacement inserted at the same logical position is inserted after
    /// that slot and therefore paints above the outgoing child.
    order: Rc<RefCell<Vec<Rc<dyn UIElementExt>>>>,
    owner: Weak<dyn UIElementExt>,
}

impl UIElementVisualCollection {
    pub fn new(owner: Weak<dyn UIElementExt>) -> Self {
        Self {
            storage: Rc::new(RefCell::new(Vec::new())),
            exiting: Rc::new(RefCell::new(Vec::new())),
            order: Rc::new(RefCell::new(Vec::new())),
            owner,
        }
    }
    pub fn owner_rc(&self) -> Option<Rc<dyn UIElementExt>> {
        self.owner.upgrade()
    }
    pub fn add(&self, child: Rc<dyn UIElementExt>) {
        if let Some(owner) = self.owner_rc() {
            *child.as_ui_element().visual_parent.borrow_mut() = Some(Rc::downgrade(&owner));
            // A new Visual parent can change every inherited layout input of the subtree.
            crate::ui::layout_cache::mark_subtree_stale(child.as_ui_element());
            owner.invalidate_measure();
        }
        self.storage.borrow_mut().push(child.clone());
        self.order.borrow_mut().push(child.clone());
        if let Some(owner) = self.owner_rc() {
            record_layout_reflow_intent(owner.as_ui_element());
            child.run_mount_hooks();
        }
    }
    pub fn insert(&self, index: usize, child: Rc<dyn UIElementExt>) {
        if let Some(owner) = self.owner_rc() {
            *child.as_ui_element().visual_parent.borrow_mut() = Some(Rc::downgrade(&owner));
            // A new Visual parent can change every inherited layout input of the subtree.
            crate::ui::layout_cache::mark_subtree_stale(child.as_ui_element());
            owner.invalidate_measure();
        }
        let anchor = {
            let storage = self.storage.borrow();
            storage.get(index).cloned()
        };
        let insertion_index = index.min(self.storage.borrow().len());
        self.storage
            .borrow_mut()
            .insert(insertion_index, child.clone());
        let order_index = anchor
            .and_then(|anchor| {
                self.order
                    .borrow()
                    .iter()
                    .position(|candidate| Rc::ptr_eq(candidate, &anchor))
            })
            .unwrap_or_else(|| self.order.borrow().len());
        self.order.borrow_mut().insert(order_index, child.clone());
        if let Some(owner) = self.owner_rc() {
            record_layout_reflow_intent(owner.as_ui_element());
            child.run_mount_hooks();
        }
    }
    /// Removes the first entry pointer-equal to `child`, if any — returns whether one was found.
    pub fn remove(&self, child: &Rc<dyn UIElementExt>) -> bool {
        // `storage`'s `borrow_mut()` must end *before* `invalidate_measure()` runs, not stay held
        // for the rest of the function — on a backend whose relayout is synchronous (WinUI3), that
        // call can re-enter this same collection's `to_vec()`/`borrow()` (e.g. via
        // `ControlTemplateProvider::prepare` re-measuring the owning `Control`), which panics with
        // "already mutably borrowed". `add`/`insert`/`remove_at`/`clear` below already avoid this;
        // this scoped block brings `remove` in line with them.
        let removed = {
            let mut storage = self.storage.borrow_mut();
            storage
                .iter()
                .position(|c| Rc::ptr_eq(c, child))
                .map(|index| storage.remove(index))
        };
        let Some(removed) = removed else {
            // An exit transition has already moved this child out of the active storage. The
            // logical collection still calls this method while removing its own entry, but the
            // retained Visual must keep its parent edge until `finish_exit`.
            if self
                .exiting
                .borrow()
                .iter()
                .any(|candidate| Rc::ptr_eq(candidate, child))
            {
                if let Some(owner) = self.owner_rc() {
                    owner.invalidate_measure();
                }
            }
            return false;
        };
        *removed.as_ui_element().visual_parent.borrow_mut() = None;
        self.order
            .borrow_mut()
            .retain(|candidate| !Rc::ptr_eq(candidate, &removed));
        if let Some(owner) = self.owner_rc() {
            record_layout_reflow_intent(owner.as_ui_element());
            owner.invalidate_measure();
        }
        true
    }
    pub fn remove_at(&self, index: usize) -> Rc<dyn UIElementExt> {
        let child = self.storage.borrow_mut().remove(index);
        *child.as_ui_element().visual_parent.borrow_mut() = None;
        self.order
            .borrow_mut()
            .retain(|candidate| !Rc::ptr_eq(candidate, &child));
        if let Some(owner) = self.owner_rc() {
            record_layout_reflow_intent(owner.as_ui_element());
            owner.invalidate_measure();
        }
        child
    }
    pub fn clear(&self) {
        let children = std::mem::take(&mut *self.storage.borrow_mut());
        let removed_active = !children.is_empty();
        for child in children {
            *child.as_ui_element().visual_parent.borrow_mut() = None;
        }
        let exiting = std::mem::take(&mut *self.exiting.borrow_mut());
        for child in exiting {
            *child.as_ui_element().visual_parent.borrow_mut() = None;
        }
        self.order.borrow_mut().clear();
        if let Some(owner) = self.owner_rc() {
            if removed_active {
                record_layout_reflow_intent(owner.as_ui_element());
            }
            owner.invalidate_measure();
        }
    }
    pub fn len(&self) -> usize {
        self.storage.borrow().len() + self.exiting.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.storage.borrow().is_empty() && self.exiting.borrow().is_empty()
    }
    pub fn to_vec(&self) -> Vec<Rc<dyn UIElementExt>> {
        self.order.borrow().clone()
    }

    /// Moves an active child to the retained Visual-only set without clearing its Visual parent.
    /// The logical collection can then remove its own entry while layout and input immediately
    /// exclude the child through `VisualParticipation::Exiting`; render traversal still sees it.
    pub fn begin_exit(&self, child: &Rc<dyn UIElementExt>) -> bool {
        let removed = {
            let mut storage = self.storage.borrow_mut();
            storage
                .iter()
                .position(|candidate| Rc::ptr_eq(candidate, child))
                .map(|index| storage.remove(index))
        };
        let Some(removed) = removed else {
            return self
                .exiting
                .borrow()
                .iter()
                .any(|candidate| Rc::ptr_eq(candidate, child));
        };
        self.exiting.borrow_mut().push(removed);
        if let Some(owner) = self.owner_rc() {
            record_layout_reflow_intent(owner.as_ui_element());
            owner.invalidate_measure();
            owner.invalidate_render();
        }
        true
    }

    /// Removes a child retained only for an exit transition and clears its Visual parent edge.
    pub fn finish_exit(&self, child: &Rc<dyn UIElementExt>) -> bool {
        let removed = {
            let mut exiting = self.exiting.borrow_mut();
            exiting
                .iter()
                .position(|candidate| Rc::ptr_eq(candidate, child))
                .map(|index| exiting.remove(index))
        };
        let Some(removed) = removed else {
            return false;
        };
        self.order
            .borrow_mut()
            .retain(|candidate| !Rc::ptr_eq(candidate, &removed));
        *removed.as_ui_element().visual_parent.borrow_mut() = None;
        if let Some(owner) = self.owner_rc() {
            owner.invalidate_measure();
            owner.invalidate_render();
        }
        true
    }
}

/// The Logical-tree-shaped child list a container (`Layout`/`Control` family) declares in
/// the DSL — WinUI3's own `UIElementCollection` (docs/design/runtime/ui_tree_design.md), e.g.
/// `Panel.Children`. There is no separate, generically-traversable Logical tree: this is simply the
/// convenience API a *particular* component exposes for its own children, which automatically stays
/// in sync with the real Visual tree — `add`/`insert`/`remove`/`remove_at`/`clear` all mutate the
/// its own storage and additionally keeps each affected child's Logical `parent` pointer correct.
/// Deliberately has no way to replace its storage wholesale (no `set_children`) — every mutation
/// goes through one of these add/remove operations, so the Visual tree can never silently drift out
/// of sync with whatever a container thinks its own children are.
#[derive(Clone)]
pub struct UIElementCollection {
    storage: Rc<RefCell<Vec<Rc<dyn UIElementExt>>>>,
    owner: Weak<dyn UIElementExt>,
}

impl UIElementCollection {
    pub fn new(owner: Weak<dyn UIElementExt>) -> Self {
        Self {
            storage: Rc::new(RefCell::new(Vec::new())),
            owner,
        }
    }
    fn owner_rc(&self) -> Option<Rc<dyn UIElementExt>> {
        self.owner.upgrade()
    }
    pub fn add(&self, child: Rc<dyn UIElementExt>) {
        if let Some(owner) = self.owner_rc() {
            *child.as_ui_element().parent.borrow_mut() = Some(Rc::downgrade(&owner));
        }
        if let Some(owner) = self.owner_rc() {
            owner.as_ui_element().visual_collection.add(child.clone());
        }
        self.storage.borrow_mut().push(child);
    }
    pub fn insert(&self, index: usize, child: Rc<dyn UIElementExt>) {
        if let Some(owner) = self.owner_rc() {
            *child.as_ui_element().parent.borrow_mut() = Some(Rc::downgrade(&owner));
        }
        if let Some(owner) = self.owner_rc() {
            owner
                .as_ui_element()
                .visual_collection
                .insert(index, child.clone());
        }
        self.storage.borrow_mut().insert(index, child);
    }
    pub fn remove(&self, child: &Rc<dyn UIElementExt>) -> bool {
        let mut storage = self.storage.borrow_mut();
        let removed = storage
            .iter()
            .position(|candidate| Rc::ptr_eq(candidate, child))
            .map(|index| storage.remove(index));
        drop(storage);
        if let Some(removed) = removed {
            *child.as_ui_element().parent.borrow_mut() = None;
            if let Some(owner) = self.owner_rc() {
                owner.as_ui_element().visual_collection.remove(&removed);
            }
            true
        } else {
            false
        }
    }
    pub fn remove_at(&self, index: usize) -> Rc<dyn UIElementExt> {
        let child = self.storage.borrow_mut().remove(index);
        *child.as_ui_element().parent.borrow_mut() = None;
        if let Some(owner) = self.owner_rc() {
            owner.as_ui_element().visual_collection.remove(&child);
        }
        child
    }
    pub fn clear(&self) {
        for child in self.to_vec() {
            *child.as_ui_element().parent.borrow_mut() = None;
            if let Some(owner) = self.owner_rc() {
                owner.as_ui_element().visual_collection.remove(&child);
            }
        }
        self.storage.borrow_mut().clear();
    }
    pub fn len(&self) -> usize {
        self.storage.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.storage.borrow().is_empty()
    }
    pub fn to_vec(&self) -> Vec<Rc<dyn UIElementExt>> {
        self.storage.borrow().clone()
    }
}

/// Lets a `Layout`-family container's own `UIElementCollection` (`VerticalLayout`/`HorizontalLayout`/
/// `Grid`'s `children`) serve as a dynamic-child-range host the exact same way `TabView`/`Menu`/
/// `MenuBar`'s own dedicated `ListExt` implementors already do (`elwindui-codegen`'s
/// `DynamicChildSlot::replace_children`/`replace_rc_items`, driving `if`/`for`/`match` inside a
/// DSL view) — every method here already exists verbatim as one of `UIElementCollection`'s own
/// inherent methods just above; this only adds the trait so a `&UIElementCollection` can also be used
/// as `&dyn ListExt<dyn UIElementExt>` where the generated code needs one. The inherent methods
/// remain what ordinary `.add(..)`-style call sites resolve to (inherent methods take priority over
/// trait methods for a concrete receiver type) — this impl only matters for `dyn`-erased callers.
impl ListExt<dyn UIElementExt> for UIElementCollection {
    fn add(&self, item: Rc<dyn UIElementExt>) {
        UIElementCollection::add(self, item);
    }
    fn insert(&self, index: usize, item: Rc<dyn UIElementExt>) {
        UIElementCollection::insert(self, index, item);
    }
    fn remove(&self, item: &Rc<dyn UIElementExt>) -> bool {
        UIElementCollection::remove(self, item)
    }
    fn remove_at(&self, index: usize) -> Rc<dyn UIElementExt> {
        UIElementCollection::remove_at(self, index)
    }
    fn clear(&self) {
        UIElementCollection::clear(self);
    }
    fn len(&self) -> usize {
        UIElementCollection::len(self)
    }
    fn is_empty(&self) -> bool {
        UIElementCollection::is_empty(self)
    }
    fn to_vec(&self) -> Vec<Rc<dyn UIElementExt>> {
        UIElementCollection::to_vec(self)
    }
}

/// A generic, `Vec`-like collection abstraction — `add`/`insert`/`remove`/`remove_at`/`clear`/
/// `len`/`is_empty`/`to_vec` mirror `UIElementCollection`'s own method set (see that struct's own
/// doc comment), minus the `UIElement`-tree-specific `parent`-pointer wiring `add`/`insert`/
/// `remove`/`remove_at` do there — `ListExt<T>` items aren't necessarily `UIElement`s at all (e.g.
/// `Menu::items`/`MenuBar::items` hold `Rc<dyn MenuItemExt>`/`Rc<dyn MenuBarItemExt>`, neither of
/// which is part of the `UIElement` visual tree). A plain hand-written trait, not `#[class]`-managed:
/// `ListExt<T>` is a generic utility type, one level below the class hierarchy, the same way
/// `UIElementCollection` itself is a plain hand-written struct. Core's `Menu`, `MenuBar`, `TabView`
/// and `Dropdown` implement it over their own `ChildList`.
pub trait ListExt<T: ?Sized> {
    fn add(&self, item: Rc<T>);
    fn insert(&self, index: usize, item: Rc<T>);
    fn remove(&self, item: &Rc<T>) -> bool;
    fn remove_at(&self, index: usize) -> Rc<T>;
    fn clear(&self);
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool;
    fn to_vec(&self) -> Vec<Rc<T>>;
}

/// The mutation surface a [`DynamicChildSlot`] needs from a generated component's content
/// collection. Existing framework list implementations use [`ListExt`] directly; generated
/// components may instead expose an ordinary `Vec<Rc<T>>` property and implement this small
/// framework-owned adapter by forwarding each operation through their generated storage.
///
/// Keeping this boundary in core avoids requiring a component library to manufacture a fake
/// `ui` namespace or to implement the foreign [`ListExt`] trait for the foreign `Vec` type. The
/// blanket implementation preserves the existing `ListExt` path unchanged.
pub trait DynamicChildHost<T: ?Sized> {
    fn insert(&self, index: usize, item: Rc<T>);
    fn remove(&self, item: &Rc<T>) -> bool;
    fn remove_at(&self, index: usize) -> Rc<T>;

    /// Publishes one completed dynamic collection mutation after all raw operations have settled.
    ///
    /// Generated component hosts override this to dispatch their normal property-change cascade;
    /// ordinary `ListExt` hosts keep the historical behavior through the no-op default.
    fn commit_dynamic_update(&self) {}
}

impl<T: ?Sized, H: ListExt<T> + ?Sized> DynamicChildHost<T> for H {
    fn insert(&self, index: usize, item: Rc<T>) {
        ListExt::insert(self, index, item);
    }

    fn remove(&self, item: &Rc<T>) -> bool {
        ListExt::remove(self, item)
    }

    fn remove_at(&self, index: usize) -> Rc<T> {
        ListExt::remove_at(self, index)
    }
}

/// Backing storage for a [`ListExt`] implementation: an ordered `Rc<T>` list with identity
/// (`Rc::ptr_eq`) removal, and nothing else.
///
/// Every backend's `Menu::items` / `MenuBar::items` / `TabView::children` needs exactly this same
/// bookkeeping plus one backend-specific "now re-sync the native widget" call, so the bookkeeping
/// half lives here and each backend's `ListExt` impl becomes delegation + its own `rebuild()`.
/// Deliberately hook-free — a caller that needs a pre-step (`TabView::add`'s header-listener
/// attach, say) does it around the delegation rather than handing this type a callback, keeping it
/// a plain container. This is `UIElementCollection`'s sibling for lists that are *not* part of the
/// visual tree and therefore have no parent/visual-collection wiring to maintain.
pub struct ChildList<T: ?Sized> {
    items: RefCell<Vec<Rc<T>>>,
}

impl<T: ?Sized> Default for ChildList<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: ?Sized> ChildList<T> {
    pub fn new() -> Self {
        Self {
            items: RefCell::new(Vec::new()),
        }
    }
    pub fn add(&self, item: Rc<T>) {
        self.items.borrow_mut().push(item);
    }
    /// `index` is clamped to the current length, so an out-of-range insert appends rather than
    /// panicking the way `Vec::insert` would.
    pub fn insert(&self, index: usize, item: Rc<T>) {
        let mut items = self.items.borrow_mut();
        let index = index.min(items.len());
        items.insert(index, item);
    }
    /// Identity-based (`Rc::ptr_eq`), not value-based — `T` is a trait object with no `PartialEq`.
    pub fn remove(&self, item: &Rc<T>) -> bool {
        let mut items = self.items.borrow_mut();
        let Some(index) = items
            .iter()
            .position(|candidate| Rc::ptr_eq(candidate, item))
        else {
            return false;
        };
        items.remove(index);
        true
    }
    pub fn remove_at(&self, index: usize) -> Rc<T> {
        self.items.borrow_mut().remove(index)
    }
    pub fn clear(&self) {
        self.items.borrow_mut().clear();
    }
    /// Swaps the whole contents in one shot. The reconciling `set_children` implementations use
    /// this with a vector they built from [`Self::to_vec`], so the native add/remove calls their
    /// diff triggers happen with *no* borrow of this list outstanding — holding a `RefCell` borrow
    /// across a call back into backend/user code is the shape that produced the `makeFirstResponder`
    /// double-borrow panic (see `focus`'s own notes), so this type offers no `retain`-style
    /// borrow-holding callback API.
    pub fn replace_all(&self, items: Vec<Rc<T>>) {
        *self.items.borrow_mut() = items;
    }
    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.borrow().is_empty()
    }
    pub fn to_vec(&self) -> Vec<Rc<T>> {
        self.items.borrow().clone()
    }

    /// Panics with a diagnostic when `item` is already in this list. For lists whose items are
    /// shown as native entries (`Menu`, `MenuBar`, `TabView`): a native entry can only be in one
    /// place, so an item may appear at most once (`ui_spec.md`). Call it before any mutation.
    pub fn assert_absent(&self, item: &Rc<T>, owner: &str) {
        if self
            .items
            .borrow()
            .iter()
            .any(|existing| Rc::ptr_eq(existing, item))
        {
            duplicate_item_panic(owner);
        }
    }
}

/// Panics with the same diagnostic as [`ChildList::assert_absent`] when `items` holds the same
/// `Rc` more than once (a whole-list replacement such as `TabView::set_children`).
pub(crate) fn assert_distinct_items<T: ?Sized>(items: &[Rc<T>], owner: &str) {
    for (index, item) in items.iter().enumerate() {
        if items[..index]
            .iter()
            .any(|earlier| Rc::ptr_eq(earlier, item))
        {
            duplicate_item_panic(owner);
        }
    }
}

fn duplicate_item_panic(owner: &str) -> ! {
    panic!(
        "elwindui: this item is already in the `{owner}`'s list. An item can appear only once in          one list, because its native entry cannot be shown in two places; remove it before          inserting it again."
    )
}

/// The single-parent lease of a list item whose native entry can be attached to only one native
/// parent (`MenuItem` in a `Menu`, `MenuBarItem` in a `MenuBar`, `TabViewItem` in a `TabView`;
/// `ui_spec.md` §9, Issue #323). The item stores only a `Weak` to its owner, so there is no strong
/// cycle and a dropped owner frees the lease. The owning list checks the lease before any change,
/// claims it once the item is accepted, and releases it only after its native push for a removal has
/// completed and only while it still owns the item (see [`ParentLease::release`]).
///
/// The borrow is never held across a backend or user call.
pub(crate) struct ParentLease<P: ?Sized> {
    owner: RefCell<Option<Weak<P>>>,
}

impl<P: ?Sized> ParentLease<P> {
    pub(crate) fn new() -> Self {
        Self {
            owner: RefCell::new(None),
        }
    }

    /// Panics with a diagnostic when the item belongs to a live owner other than `owner`. Changes
    /// nothing.
    pub(crate) fn check(&self, owner: &Weak<P>, item: &str, parent: &str) {
        if self.is_foreign(owner) {
            foreign_owner_panic(item, parent);
        }
    }

    /// Whether the item belongs to a live owner other than `owner`.
    fn is_foreign(&self, owner: &Weak<P>) -> bool {
        match &*RefCell::borrow(&self.owner) {
            Some(current) => {
                !Weak::<P>::ptr_eq(current, owner) && Weak::<P>::strong_count(current) > 0
            }
            None => false,
        }
    }

    /// Records `owner` as the item's owner. Call it after [`ParentLease::check`] passed.
    pub(crate) fn claim(&self, owner: &Weak<P>) {
        *RefCell::borrow_mut(&self.owner) = Some(owner.clone());
    }

    /// Frees the lease if `owner` still holds it. The caller releases only items absent from its
    /// final list, after the native detach / content retirement of the removal completed.
    /// Returns whether the lease was released.
    pub(crate) fn release(&self, owner: &Weak<P>) -> bool {
        let mut current = RefCell::borrow_mut(&self.owner);
        let held = matches!(&*current, Some(current) if Weak::<P>::ptr_eq(current, owner));
        if held {
            *current = None;
        }
        held
    }
}

/// Releases the lease of every item of `removed` that is absent from `remaining` (a reentrant push
/// may have inserted it again) and still owned by `owner`; `on_release` runs for each released item.
pub(crate) fn release_removed_items<T: ?Sized, P: ?Sized>(
    removed: &[Rc<T>],
    remaining: &[Rc<T>],
    owner: &Weak<P>,
    lease: impl Fn(&T) -> &ParentLease<P>,
    on_release: impl Fn(&T),
) {
    for item in removed {
        if remaining.iter().any(|kept| Rc::ptr_eq(kept, item)) {
            continue;
        }
        if lease(item).release(owner) {
            on_release(item);
        }
    }
}

/// A property that owns at most one value whose native entry can be attached to only one native
/// parent: `MenuBarItem.submenu`, and the `menu_bar` of `Window` and `ApplicationMenu`
/// (`ui_spec.md` §9, Issue #326).
///
/// The value's [`ParentLease`] refers to this slot's token, not to the owning component, so the same
/// lease works whatever type owns the slot, and it is free as soon as the slot is dropped.
pub(crate) struct OwnedSlot<T: ?Sized> {
    token: Rc<()>,
    value: RefCell<Option<Rc<T>>>,
}

impl<T: ?Sized> OwnedSlot<T> {
    pub(crate) fn new() -> Self {
        Self {
            token: Rc::new(()),
            value: RefCell::new(None),
        }
    }

    pub(crate) fn get(&self) -> Option<Rc<T>> {
        RefCell::borrow(&self.value).clone()
    }

    /// Stores `new` and calls `push` with it, then frees the previous value's lease. Setting the
    /// current value again does nothing.
    ///
    /// Panics before any change when `new` belongs to another live slot; `what` names the value's
    /// type and `places` the properties that can hold it. `push` must detach the previous native
    /// entry before it attaches the new one. No borrow is held across `push`, which may re-enter.
    pub(crate) fn replace(
        &self,
        new: Option<Rc<T>>,
        lease: impl Fn(&T) -> &ParentLease<()>,
        what: &str,
        places: &str,
        push: impl FnOnce(Option<&Rc<T>>),
    ) {
        let same = match (&*RefCell::borrow(&self.value), &new) {
            (Some(current), Some(new)) => Rc::ptr_eq(current, new),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let token = Rc::downgrade(&self.token);
        if let Some(new) = &new {
            if lease(new).is_foreign(&token) {
                panic!(
                    "elwindui: this `{what}` is already set as {places}. A `{what}` can be in only \
                     one place at a time, because its native entry cannot be shown in two places; \
                     set another value there, or close or drop its owner, before setting it here. \
                     To show the same commands in both places, create a separate `{what}`."
                );
            }
            lease(new).claim(&token);
        }
        // The previous value stays alive until its native entry is detached.
        let previous = self.value.replace(new.clone());
        push(new.as_ref());
        let Some(previous) = previous else { return };
        let is_back = RefCell::borrow(&self.value)
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, &previous));
        if !is_back {
            lease(&previous).release(&token);
        }
    }
}

fn foreign_owner_panic(item: &str, parent: &str) -> ! {
    panic!(
        "elwindui: this `{item}` already belongs to another `{parent}`. An item can belong to only          one `{parent}` at a time, because its native entry cannot be shown in two places; remove it          from that `{parent}` (`remove`, `remove_at` or `clear`) before adding it here. To share a          command, create a separate `{item}` with the same handler."
    )
}

/// State owned by a generated dynamic child range. It is deliberately not a `UIElement`: callers
/// pass the resolved parent collection on every update, so `for`/`if`/`match` insert their actual
/// children directly into that collection. For `Vec<Rc<U>>` sources, unchanged source identities
/// retain their already-constructed child instances.
pub struct DynamicChildSlot<T: ?Sized> {
    rows: RowList<T>,
    /// The slot's range of its host, as last written.
    applied: RefCell<Vec<Presented<T>>>,
    /// Whether the range is being written, and was asked to be written again meanwhile.
    reconciling: Cell<bool>,
    reconcile_again: Cell<bool>,
    /// The revision of the collection the items were built from (`Self::set_revision`).
    revision: Cell<Option<u64>>,
    /// The row that owns the slot is gone.
    closed: Cell<bool>,
}

/// A dynamic child together with subscriptions that must live exactly as long as that child.
/// This is an ownership record, not a UI node: the contained elements are inserted directly in the
/// parent's declared content collection.
pub struct DynamicChild<T: ?Sized> {
    contents: Vec<RowContent<T>>,
    subscriptions: RefCell<Vec<crate::reactive::Subscription>>,
    transition: Option<crate::ui::Transition>,
    /// The elements of a row until a slot or a single content takes them.
    unplaced: RefCell<UnplacedElements>,
    /// Building it was given up, so it is not kept for the next refresh.
    incomplete: bool,
}

/// A row, or an arm in one, whose building was given up.
impl<T: ?Sized> Default for DynamicChild<T> {
    fn default() -> Self {
        Self {
            incomplete: true,
            ..Self::with_contents(Vec::new(), Vec::new())
        }
    }
}

/// One part of what a `for` row, or a branch in one, shows (Issue #468).
#[doc(hidden)]
pub enum RowContent<T: ?Sized> {
    Child(Rc<T>),
    /// An `if`/`match` of the row: the elements of the selected arm.
    Branch(Rc<RowBranch<T>>),
    /// A `for` of the row.
    Rows(Rc<RowList<T>>),
}

/// An element with the transition it enters and leaves with.
type Presented<T> = (Rc<T>, Option<crate::ui::Transition>);

impl<T: ?Sized> DynamicChild<T> {
    pub fn new(child: Rc<T>) -> Self {
        Self::with_children(vec![child], Vec::new())
    }

    pub fn with_subscriptions(
        child: Rc<T>,
        subscriptions: Vec<crate::reactive::Subscription>,
    ) -> Self {
        Self::with_children(vec![child], subscriptions)
    }

    pub fn with_children(
        children: Vec<Rc<T>>,
        subscriptions: Vec<crate::reactive::Subscription>,
    ) -> Self {
        Self::with_contents(
            children.into_iter().map(RowContent::Child).collect(),
            subscriptions,
        )
    }

    #[doc(hidden)]
    pub fn with_contents(
        contents: Vec<RowContent<T>>,
        subscriptions: Vec<crate::reactive::Subscription>,
    ) -> Self {
        Self {
            contents,
            subscriptions: RefCell::new(subscriptions),
            transition: None,
            unplaced: RefCell::default(),
            incomplete: false,
        }
    }

    /// Makes it the owner of `elements`, which it consists of, until they are placed.
    #[doc(hidden)]
    pub fn of_row(self, elements: UnplacedElements) -> Self {
        self.unplaced.replace(elements);
        self
    }

    fn is_complete(&self) -> bool {
        !self.incomplete
            && self.contents.iter().all(|content| match content {
                RowContent::Child(_) => true,
                RowContent::Branch(branch) => {
                    branch.shown().is_none_or(|shown| shown.is_complete())
                }
                RowContent::Rows(rows) => rows.is_complete(),
            })
    }

    pub fn with_transition(mut self, transition: crate::ui::Transition) -> Self {
        self.transition = Some(transition);
        self
    }

    /// The elements it currently consists of, in order.
    pub fn children(&self) -> Vec<Rc<T>> {
        let mut presented = Vec::new();
        self.present(None, &mut presented);
        presented.into_iter().map(|(child, _)| child).collect()
    }

    fn present(&self, outer: Option<&crate::ui::Transition>, out: &mut Vec<Presented<T>>) {
        self.unplaced.borrow_mut().placed();
        let transition = self.transition.as_ref().or(outer);
        for content in &self.contents {
            match content {
                RowContent::Child(child) => out.push((Rc::clone(child), transition.cloned())),
                RowContent::Branch(branch) => {
                    let shown = branch.shown();
                    if let Some(shown) = shown {
                        shown.present(transition, out);
                    }
                }
                RowContent::Rows(rows) => rows.present(transition, out),
            }
        }
    }

    fn release_subscriptions(&self) {
        let subscriptions = std::mem::take(&mut *self.subscriptions.borrow_mut());
        drop(subscriptions);
        for content in &self.contents {
            match content {
                RowContent::Child(_) => {}
                RowContent::Branch(branch) => {
                    let shown = branch.shown();
                    if let Some(shown) = shown {
                        shown.release_subscriptions();
                    }
                }
                RowContent::Rows(rows) => rows.release_subscriptions(),
            }
        }
    }
}

/// What the value taken out by an arm's pattern is compared by. Made by [`BranchValue`].
#[doc(hidden)]
#[derive(Clone)]
pub enum BranchKey {
    /// The arm takes nothing out.
    Arm,
    /// An `Rc`, kept alive so that its address stays unique.
    Identity(*const (), Rc<dyn Any>),
    /// A value without identity: every evaluation is a new one.
    Value,
}

impl BranchKey {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Arm, Self::Arm) => true,
            (Self::Identity(left, _), Self::Identity(right, _)) => left == right,
            _ => false,
        }
    }
}

/// Autoref dispatch for [`BranchKey`]: `(&BranchValue(&shared)).branch_key()`, where `shared` is
/// the value the row shares with the arm.
#[doc(hidden)]
pub struct BranchValue<'a, T>(pub &'a Rc<T>);

#[doc(hidden)]
pub trait RcBranchValue {
    fn branch_key(&self) -> BranchKey;
}

impl<T: ?Sized + 'static> RcBranchValue for BranchValue<'_, Rc<T>> {
    fn branch_key(&self) -> BranchKey {
        BranchKey::Identity(
            Rc::as_ptr(&**self.0) as *const (),
            Rc::clone(self.0) as Rc<dyn Any>,
        )
    }
}

#[doc(hidden)]
pub trait PlainBranchValue {
    fn branch_key(&self) -> BranchKey {
        BranchKey::Value
    }
}

impl<T> PlainBranchValue for &BranchValue<'_, T> {}

/// An `if`/`match` inside a `for` row (Issue #468). It only keeps the selected arm's elements; the
/// [`DynamicChildSlot`] the row belongs to places them (`DynamicChildSlot::reconcile`).
#[doc(hidden)]
pub struct RowBranch<T: ?Sized> {
    shown: RefCell<Option<(usize, BranchKey, Rc<DynamicChild<T>>)>>,
    /// The row is gone.
    closed: Cell<bool>,
}

impl<T: ?Sized> Default for RowBranch<T> {
    fn default() -> Self {
        Self {
            shown: RefCell::new(None),
            closed: Cell::new(false),
        }
    }
}

impl<T: ?Sized> RowBranch<T> {
    /// Selects `arm`, built only if another one, or the same one for another value, was shown.
    /// Returns whether it was built.
    pub fn select(
        &self,
        arm: usize,
        key: BranchKey,
        build: impl FnOnce() -> DynamicChild<T>,
    ) -> bool {
        let same = self
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|(shown, shown_key, built)| {
                *shown == arm && shown_key.is_same(&key) && built.is_complete()
            });
        if same {
            return false;
        }
        let built = Rc::new(build());
        // The previous arm stops observing at once; its elements leave the tree when the slot is
        // reconciled. Its values are dropped after the borrow ends.
        let previous = self.shown.replace(Some((arm, key, built)));
        if let Some((_, _, previous)) = previous {
            previous.release_subscriptions();
        }
        true
    }

    fn shown(&self) -> Option<Rc<DynamicChild<T>>> {
        self.shown
            .borrow()
            .as_ref()
            .map(|(_, _, shown)| Rc::clone(shown))
    }

    /// The selected arm's only element, for content that holds exactly one. `None` while an arm
    /// around the branch is being left, and once the row is gone: what was built for it since then
    /// is unmounted with the branch.
    pub fn first_child(&self) -> Option<Rc<T>> {
        if self.closed.get() {
            return None;
        }
        self.shown()
            .and_then(|shown| shown.children().into_iter().next())
    }
}

impl<T: ?Sized + 'static> RowBranch<T> {
    /// Ends the branch together with the row whose element has it as its single content.
    pub fn close(&self) {
        self.closed.set(true);
        let shown = self.shown();
        if let Some(shown) = shown {
            shown.release_subscriptions();
        }
    }

    /// `child` was written into its host. An element that left for it may have removed the row,
    /// and the host with it, before `child` was in there.
    pub fn written(&self, child: &Rc<T>) {
        if self.closed.get() {
            teardown_dynamic_child(child);
        }
    }
}

/// The rows of one `for`, without the elements' host.
#[doc(hidden)]
pub struct RowList<T: ?Sized> {
    keys: RefCell<Vec<usize>>,
    items: RefCell<Vec<Rc<DynamicChild<T>>>>,
}

impl<T: ?Sized> Default for RowList<T> {
    fn default() -> Self {
        Self {
            keys: RefCell::new(Vec::new()),
            items: RefCell::new(Vec::new()),
        }
    }
}

impl<T: ?Sized> RowList<T> {
    /// The rows of `items`, which keep the row of an item that was there before. An item that is
    /// there twice has two rows.
    pub fn set_rc_items<U: ?Sized + 'static>(
        &self,
        items: &[Rc<U>],
        render: impl Fn(&Rc<U>) -> DynamicChild<T>,
    ) {
        let previous_keys = self.keys.borrow().clone();
        let previous_items = self.items.borrow().clone();
        let mut previous_indices = HashMap::with_capacity(previous_keys.len());
        for (index, key) in previous_keys.iter().enumerate() {
            previous_indices
                .entry(*key)
                .or_insert_with(VecDeque::new)
                .push_back(index);
        }
        let mut next_keys = Vec::with_capacity(items.len());
        let mut next_items = Vec::with_capacity(items.len());
        for item in items {
            let key = Rc::as_ptr(item) as *const () as usize;
            let rendered = previous_indices
                .get_mut(&key)
                .and_then(VecDeque::pop_front)
                .map(|index| Rc::clone(&previous_items[index]))
                .filter(|row| row.is_complete())
                .unwrap_or_else(|| Rc::new(render(item)));
            next_keys.push(key);
            next_items.push(rendered);
        }
        self.set(next_keys, next_items);
    }

    /// New rows for `items`. Each item is shared with `render`, so that a row can keep it.
    pub fn set_items<U>(
        &self,
        items: impl IntoIterator<Item = U>,
        render: impl Fn(&Rc<U>) -> DynamicChild<T>,
    ) {
        let items = items
            .into_iter()
            .map(|item| Rc::new(render(&Rc::new(item))))
            .collect();
        self.set(Vec::new(), items);
    }

    fn is_complete(&self) -> bool {
        self.items.borrow().iter().all(|row| row.is_complete())
    }

    /// The previous rows end here, even if an update of one of them is what changed the rows and
    /// still holds it. They are dropped after the borrows end: they own application values.
    fn set(&self, keys: Vec<usize>, items: Vec<Rc<DynamicChild<T>>>) {
        *self.keys.borrow_mut() = keys;
        let kept: HashSet<_> = items.iter().map(Rc::as_ptr).collect();
        let previous = self.items.replace(items);
        for row in &previous {
            if !kept.contains(&Rc::as_ptr(row)) {
                row.release_subscriptions();
            }
        }
    }

    fn present(&self, outer: Option<&crate::ui::Transition>, out: &mut Vec<Presented<T>>) {
        let items = self.items.borrow().clone();
        for item in items {
            item.present(outer, out);
        }
    }

    fn release_subscriptions(&self) {
        let items = self.items.borrow().clone();
        for item in items {
            item.release_subscriptions();
        }
    }
}

impl<T: ?Sized> Default for DynamicChildSlot<T> {
    fn default() -> Self {
        Self {
            rows: RowList::default(),
            applied: RefCell::new(Vec::new()),
            reconciling: Cell::new(false),
            reconcile_again: Cell::new(false),
            revision: Cell::new(None),
            closed: Cell::new(false),
        }
    }
}

/// The slot of an element in a row. A host with a single content has none (`()`).
#[doc(hidden)]
pub trait RowSlot {
    /// Ends the slot together with its row. Application code that runs while the slot is written
    /// may remove the row: nothing enters the element any more.
    fn close(&self);
}

impl RowSlot for () {
    fn close(&self) {}
}

impl<T: ?Sized> RowSlot for DynamicChildSlot<T> {
    fn close(&self) {
        self.closed.set(true);
        self.rows.release_subscriptions();
    }
}

/// Ends what the rows of a dynamic region observe once the component that owns the region is
/// unmounted (Issue #462). `()` stands for the slot of a scalar content.
#[doc(hidden)]
pub trait DynamicRegionSlot {
    fn release_subscriptions(&self) {}

    /// Unmounts what the region holds. For a view that ended while the region was built: its own
    /// unmount did not see those elements.
    fn unmount_children(&self) {}
}

impl DynamicRegionSlot for () {}

/// Autoref dispatch for what a branch or row has built:
/// `(&UnplacedElement(&built)).element()`. Anything but an element, such as an item of a menu, has
/// no lifecycle.
#[doc(hidden)]
pub struct UnplacedElement<'a, T>(pub &'a T);

#[doc(hidden)]
pub trait UnplacedUi {
    fn element(&self) -> Option<Rc<dyn UIElementExt>>;
}

impl<T: UIElementExt> UnplacedUi for UnplacedElement<'_, Rc<T>> {
    fn element(&self) -> Option<Rc<dyn UIElementExt>> {
        Some(self.0.clone())
    }
}

#[doc(hidden)]
pub trait UnplacedOther {
    fn element(&self) -> Option<Rc<dyn UIElementExt>> {
        None
    }
}

impl<T> UnplacedOther for &UnplacedElement<'_, T> {}

/// Elements that are built but not placed in their view yet. Dropping it unmounts them: a change
/// made while they were built ended the branch or row they were for (Issue #468).
#[doc(hidden)]
#[derive(Default)]
pub struct UnplacedElements(Vec<Rc<dyn UIElementExt>>);

impl UnplacedElements {
    pub fn add(&mut self, element: Option<Rc<dyn UIElementExt>>) {
        self.0.extend(element);
    }

    fn placed(&mut self) {
        self.0.clear();
    }
}

impl Drop for UnplacedElements {
    fn drop(&mut self) {
        for element in std::mem::take(&mut self.0) {
            unmount_subtree(&element);
        }
    }
}

impl<T: ?Sized + 'static> DynamicRegionSlot for DynamicChildSlot<T> {
    fn unmount_children(&self) {
        self.release_subscriptions();
        let applied = self.applied.borrow().clone();
        for (child, _) in &applied {
            teardown_dynamic_child(child);
        }
    }

    fn release_subscriptions(&self) {
        self.rows.release_subscriptions();
    }
}

impl<T: ?Sized + 'static> DynamicChildSlot<T> {
    /// Ends the children that did not enter the host before the slot was closed.
    fn abandon(&self, next_children: &[Presented<T>]) {
        let applied = self.applied.borrow().clone();
        for (child, _) in next_children {
            if !applied.iter().any(|(hosted, _)| same_child(hosted, child)) {
                teardown_dynamic_child(child);
            }
        }
    }

    /// Whether the slot still holds the items built from `revision` of their collection. A `for`
    /// over items without `Rc` identity is rebuilt only when this is false.
    #[doc(hidden)]
    pub fn holds_revision(&self, revision: u64) -> bool {
        self.revision.get() == Some(revision) && self.rows.is_complete()
    }

    /// Records what the current items were built from, until the slot is changed again.
    #[doc(hidden)]
    pub fn set_revision(&self, revision: u64) {
        self.revision.set(Some(revision));
    }

    /// Number of children this slot currently occupies in its parent collection.
    pub fn len(&self) -> usize {
        self.applied.borrow().len()
    }

    pub fn replace_rc_items<U: ?Sized + 'static, H: DynamicChildHost<T> + ?Sized>(
        &self,
        host: &H,
        start: usize,
        items: &[Rc<U>],
        render: impl Fn(&Rc<U>) -> DynamicChild<T>,
    ) {
        self.revision.set(None);
        self.rows.set_rc_items(items, render);
        self.reconcile(host, start);
    }

    /// Rebuilds only this slot for collections that do not provide stable `Rc` identity. Unlike
    /// `replace_rc_items`, no item instance is retained across calls; static siblings and other
    /// dynamic slots remain untouched.
    ///
    /// Each item is shared with `render`, so that a row can keep it.
    pub fn replace_items<U, H: DynamicChildHost<T> + ?Sized>(
        &self,
        host: &H,
        start: usize,
        items: impl IntoIterator<Item = U>,
        render: impl Fn(&Rc<U>) -> DynamicChild<T>,
    ) {
        self.revision.set(None);
        self.rows.set_items(items, render);
        self.reconcile(host, start);
    }

    /// Shows an `if`/`match` of a row's element, as the slot's only content.
    #[doc(hidden)]
    pub fn show_branch<H: DynamicChildHost<T> + ?Sized>(
        &self,
        host: &H,
        start: usize,
        branch: &Rc<RowBranch<T>>,
    ) {
        if self.rows.items.borrow().is_empty() {
            let content = vec![RowContent::Branch(Rc::clone(branch))];
            let row = DynamicChild::with_contents(content, Vec::new());
            self.rows.set(Vec::new(), vec![Rc::new(row)]);
        }
        self.reconcile(host, start);
    }

    pub fn replace_children<H: DynamicChildHost<T> + ?Sized>(
        &self,
        host: &H,
        start: usize,
        children: Vec<Rc<T>>,
    ) {
        self.replace_dynamic_children(
            host,
            start,
            children.into_iter().map(DynamicChild::new).collect(),
        );
    }

    /// Replaces a dynamic range while preserving per-child transition metadata.
    pub fn replace_dynamic_children<H: DynamicChildHost<T> + ?Sized>(
        &self,
        host: &H,
        start: usize,
        children: Vec<DynamicChild<T>>,
    ) {
        self.revision.set(None);
        self.rows
            .set(Vec::new(), children.into_iter().map(Rc::new).collect());
        self.reconcile(host, start);
    }

    /// Clears this slot and tears down any contained dynamic child subtrees.
    pub fn clear(&self) {
        self.revision.set(None);
        let previous = self.applied.take();
        self.rows.set(Vec::new(), Vec::new());
        for (child, _) in &previous {
            teardown_dynamic_child(child);
        }
    }

    /// Writes what the rows currently consist of into the slot's range of `host`. A row whose
    /// branch selected another arm only changes its own part of the range (Issue #468).
    #[doc(hidden)]
    pub fn reconcile<H: DynamicChildHost<T> + ?Sized>(&self, host: &H, start: usize) {
        // Entering or leaving elements run application code, which may change a row again.
        if self.reconciling.replace(true) {
            self.reconcile_again.set(true);
            return;
        }
        struct Done<'a>(&'a Cell<bool>);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _done = Done(&self.reconciling);
        loop {
            self.reconcile_again.set(false);
            self.reconcile_once(host, start);
            if !self.reconcile_again.get() {
                break;
            }
        }
    }

    /// Expected cost for `p` previous and `n` next children: `O(p + n)` when the sequence is
    /// unchanged or only appended to, plus `O(n)` per retained child that actually moves and per
    /// `Vec` shift the host performs. Identity membership is hashed, so only a real reorder scans.
    fn reconcile_once<H: DynamicChildHost<T> + ?Sized>(&self, host: &H, start: usize) {
        let previous_children = self.applied.borrow().clone();
        let mut next_children = Vec::new();
        self.rows.present(None, &mut next_children);
        if self.closed.get() {
            self.abandon(&next_children);
            return;
        }
        let host_changed = previous_children.len() != next_children.len()
            || previous_children
                .iter()
                .zip(next_children.iter())
                .any(|((previous, _), (next, _))| !same_child(previous, next));
        if !host_changed {
            *self.applied.borrow_mut() = next_children;
            return;
        }
        let transaction = current_transaction();
        let transition_animation = transaction
            .animation
            .filter(|_| !transaction.disables_animations);
        let identities = |children: &[(Rc<T>, Option<crate::ui::Transition>)]| {
            children
                .iter()
                .map(|(child, _)| child_identity(child))
                .collect::<HashSet<_>>()
        };
        let previous_identities = identities(&previous_children);
        let next_identities = identities(&next_children);
        // `current` mirrors this slot's range of `host` while it is rewritten. A child retained
        // across the update (an unchanged `Rc` item) is only *moved* — never retired and
        // re-activated, which would unmount a live subtree — and is never inserted while it is
        // still attached at its old index.
        let mut current: Vec<Rc<T>> = Vec::with_capacity(previous_children.len());
        for (child, _) in &previous_children {
            current.push(Rc::clone(child));
        }
        for index in (0..previous_children.len()).rev() {
            let (child, transition) = &previous_children[index];
            if !next_identities.contains(&child_identity(child)) {
                retire_dynamic_child(child, transition.as_ref(), transition_animation);
                host.remove_at(start + index);
                current.remove(index);
            }
        }
        for (index, (child, transition)) in next_children.iter().enumerate() {
            if current
                .get(index)
                .is_some_and(|existing| same_child(existing, child))
            {
                continue;
            }
            let retained_offset = previous_identities
                .contains(&child_identity(child))
                .then(|| {
                    current
                        .iter()
                        .skip(index + 1)
                        .position(|existing| same_child(existing, child))
                })
                .flatten();
            match retained_offset {
                Some(offset) => {
                    let from = index + 1 + offset;
                    let moved = host.remove_at(start + from);
                    host.insert(start + index, moved);
                    let moved = current.remove(from);
                    current.insert(index, moved);
                }
                None if self.closed.get() => {
                    let entered = next_children
                        .iter()
                        .filter(|(child, _)| current.iter().any(|hosted| same_child(hosted, child)))
                        .cloned()
                        .collect();
                    *self.applied.borrow_mut() = entered;
                    self.abandon(&next_children);
                    return;
                }
                None => {
                    host.insert(start + index, Rc::clone(child));
                    current.insert(index, Rc::clone(child));
                    activate_dynamic_child(child, transition.as_ref(), transition_animation);
                }
            }
        }
        *self.applied.borrow_mut() = next_children;
        host.commit_dynamic_update();
    }
}

impl DynamicChildSlot<dyn UIElementExt> {
    /// The lazy-host form of [`Self::replace_rc_items`] / [`Self::replace_items`]
    /// (`#[content(.., lazy)]`): the slot keeps one [`LazyItems`] in the host and only hands it the
    /// new items.
    #[doc(hidden)]
    pub fn replace_lazy_items<H: DynamicChildHost<dyn UIElementExt> + ?Sized>(
        &self,
        host: &H,
        start: usize,
        source: LazyItemsSource,
    ) {
        let current = match self.applied.borrow().as_slice() {
            [(child, _)] if as_lazy_items(child).is_some() => Some(Rc::clone(child)),
            _ => None,
        };
        if let Some(items) = current.as_ref().and_then(as_lazy_items) {
            items.set_source(source);
            return;
        }
        let items = LazyItems::new();
        items.set_source(source);
        self.replace_children(host, start, vec![items]);
    }
}

fn child_identity<T: ?Sized>(child: &Rc<T>) -> *const () {
    Rc::as_ptr(child) as *const ()
}

#[cfg(test)]
thread_local! {
    static CHILD_COMPARISONS: Cell<usize> = const { Cell::new(0) };
}

fn same_child<T: ?Sized>(left: &Rc<T>, right: &Rc<T>) -> bool {
    #[cfg(test)]
    CHILD_COMPARISONS.with(|comparisons| comparisons.set(comparisons.get() + 1));
    Rc::ptr_eq(left, right)
}

fn teardown_dynamic_child<T: ?Sized + 'static>(child: &Rc<T>) {
    if let Some(elem) = (child as &dyn Any).downcast_ref::<Rc<dyn UIElementExt>>() {
        crate::ui::unmount_region_subtree(elem);
    }
}

fn retire_dynamic_child<T: ?Sized + 'static>(
    child: &Rc<T>,
    transition: Option<&crate::ui::Transition>,
    animation: Option<crate::ui::Animation>,
) {
    let Some(child) = (child as &dyn Any)
        .downcast_ref::<Rc<dyn UIElementExt>>()
        .cloned()
    else {
        return;
    };
    if let (Some(transition), Some(animation)) = (transition, animation) {
        if crate::ui::start_exit_transition(&child, transition, animation) {
            return;
        }
    }
    teardown_dynamic_child(&child);
}

fn activate_dynamic_child<T: ?Sized + 'static>(
    child: &Rc<T>,
    transition: Option<&crate::ui::Transition>,
    animation: Option<crate::ui::Animation>,
) {
    let Some(child) = (child as &dyn Any)
        .downcast_ref::<Rc<dyn UIElementExt>>()
        .cloned()
    else {
        return;
    };
    if let (Some(transition), Some(animation)) = (transition, animation) {
        crate::ui::start_enter_transition(&child, transition, animation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testsupport::*;

    #[test]
    fn logical_and_visual_parents_are_set_by_collections() {
        let leaf = native("a", size(10.0, 20.0));
        let root = stack(Orientation::Vertical, 0.0, vec![Rc::clone(&leaf)]);
        assert!(Rc::ptr_eq(
            &leaf.parent().expect("leaf should have a logical parent"),
            &root
        ));
        assert!(Rc::ptr_eq(
            &leaf
                .visual_parent()
                .expect("leaf should have a visual parent"),
            &root
        ));
        assert!(root.parent().is_none());
    }

    #[test]
    fn runtime_add_and_remove_after_construction_wire_parent_and_visual_children() {
        // `UIElementCollection::add`/`remove` must work *after* the owner is already `Rc`-wrapped
        // after the owner is already constructed.
        let root = VerticalLayout::new();
        let root_erased: Rc<dyn UIElementExt> = root.clone();
        let children = root.children().clone();
        assert!(root.visual_children().is_empty());

        let child = native("a", size(10.0, 20.0));
        children.add(Rc::clone(&child));

        assert_eq!(root.visual_children().len(), 1);
        assert!(Rc::ptr_eq(
            &child
                .parent()
                .expect("add should wire the child's logical parent"),
            &root_erased
        ));
        assert!(Rc::ptr_eq(
            &child
                .visual_parent()
                .expect("add should wire the child's visual parent"),
            &root_erased
        ));

        assert!(children.remove(&child));
        assert!(root.visual_children().is_empty());
        assert!(
            child.parent().is_none(),
            "remove should clear the child's parent"
        );
        assert!(
            child.visual_parent().is_none(),
            "remove should clear the child's visual parent"
        );
    }

    /// A row of two elements with a branch between them, and the text each element shows.
    fn row_with_branch(name: &'static str) -> (Row, Rc<RowBranch<dyn UIElementExt>>) {
        let branch = Rc::new(RowBranch::default());
        let row = Row::with_contents(
            vec![
                RowContent::Child(native(name, size(1.0, 1.0))),
                RowContent::Branch(Rc::clone(&branch)),
                RowContent::Child(native(name, size(1.0, 1.0))),
            ],
            Vec::new(),
        );
        (row, branch)
    }

    type Row = DynamicChild<dyn UIElementExt>;

    fn arm(count: usize) -> Row {
        let children = (0..count).map(|_| native("arm", size(1.0, 1.0))).collect();
        Row::with_children(children, Vec::new())
    }

    /// Issue #468: a branch of a row changes only its own part of the slot's range.
    #[test]
    fn a_row_branch_changes_only_its_part_of_the_range() {
        let root = VerticalLayout::new();
        let host = root.children().clone();
        let before = native("before", size(1.0, 1.0));
        host.add(Rc::clone(&before));
        let slot = DynamicChildSlot::<dyn UIElementExt>::default();
        let items = [Rc::new(0), Rc::new(1)];
        let branches = RefCell::new(Vec::new());
        slot.replace_rc_items(&host, 1, &items, |_| {
            let (row, branch) = row_with_branch("row");
            branches.borrow_mut().push(branch);
            row
        });
        assert_eq!(slot.len(), 4);
        let fixed = root.visual_children();

        let branches = branches.into_inner();
        assert!(branches[0].select(0, BranchKey::Arm, || arm(2)));
        // Nothing is written until the slot is asked to.
        assert_eq!(root.visual_children().len(), 5);
        slot.reconcile(&host, 1);
        assert_eq!(slot.len(), 6);
        let shown = root.visual_children();
        for (old, new) in [(0, 0), (1, 1), (2, 4), (3, 5), (4, 6)] {
            assert!(Rc::ptr_eq(&fixed[old], &shown[new]));
        }

        // The same arm is kept, another one replaces it.
        assert!(!branches[0].select(0, BranchKey::Arm, || unreachable!()));
        assert!(branches[0].select(1, BranchKey::Arm, || arm(0)));
        slot.reconcile(&host, 1);
        assert_eq!(root.visual_children().len(), 5);
        assert!(shown[2].visual_parent().is_none());

        // Removing a row removes what its branch shows.
        branches[1].select(0, BranchKey::Arm, || arm(3));
        slot.reconcile(&host, 1);
        assert_eq!(root.visual_children().len(), 8);
        slot.replace_rc_items(&host, 1, &items[..1], |_| unreachable!());
        assert_eq!(root.visual_children().len(), 3);
    }

    #[test]
    fn an_arm_is_kept_for_the_same_rc_only() {
        let key = |value: &Rc<i32>| {
            let shared = Rc::new(Rc::clone(value));
            (&BranchValue(&shared)).branch_key()
        };
        let plain = || (&BranchValue(&Rc::new(1))).branch_key();
        let branch = RowBranch::<dyn UIElementExt>::default();
        let (first, second) = (Rc::new(1), Rc::new(1));
        assert!(branch.select(0, key(&first), || arm(1)));
        assert!(!branch.select(0, key(&first), || arm(1)));
        assert!(branch.select(0, key(&second), || arm(1)));
        assert!(branch.select(1, key(&second), || arm(1)));
        assert!(branch.select(0, plain(), || arm(1)));
        assert!(branch.select(0, plain(), || arm(1)));
    }

    /// An arm stops observing when another one is selected, a nested one included.
    #[test]
    fn a_replaced_arm_releases_its_subscriptions() {
        let released = Rc::new(Cell::new(0));
        let observed = |count: usize| {
            let released = Rc::clone(&released);
            let subscription = crate::reactive::Subscription::new(move || {
                released.set(released.get() + 1);
            });
            let children = (0..count).map(|_| native("arm", size(1.0, 1.0))).collect();
            Row::with_children(children, vec![subscription])
        };
        let inner = Rc::new(RowBranch::default());
        inner.select(0, BranchKey::Arm, || observed(1));
        let rows = Rc::new(RowList::default());
        rows.set_items([1, 2], |_| observed(1));
        let outer = RowBranch::<dyn UIElementExt>::default();
        outer.select(0, BranchKey::Arm, || {
            Row::with_contents(
                vec![
                    RowContent::Branch(Rc::clone(&inner)),
                    RowContent::Rows(Rc::clone(&rows)),
                ],
                Vec::new(),
            )
        });
        assert_eq!(released.get(), 0);
        outer.select(1, BranchKey::Arm, || arm(0));
        assert_eq!(released.get(), 3);
    }

    /// Issue #229: on a backend whose relayout is synchronous (WinUI3), `remove`'s
    /// `owner.invalidate_measure()` can re-enter the very collection `remove` is still mutating
    /// (e.g. `ControlTemplateProvider::prepare` re-measuring the owning `Control`, which calls
    /// `visual_children()` -> `to_vec()`). Reproduces that reentrancy directly with a
    /// `RelayoutHost` that synchronously reads the collection back from inside
    /// `request_relayout` — this panicked with "already mutably borrowed" before the fix, since
    /// `remove` used to hold `storage`'s `borrow_mut()` across the `invalidate_measure()` call.
    #[test]
    fn remove_does_not_hold_its_borrow_across_a_synchronous_relayout_reentering_the_same_collection()
     {
        struct SynchronousRelayoutHost {
            root: RefCell<Option<Rc<dyn UIElementExt>>>,
            observed_len_during_relayout: Rc<RefCell<Option<usize>>>,
        }
        impl RelayoutHost for SynchronousRelayoutHost {
            fn request_relayout(&self, _dirty_group_id: u64, _kind: InvalidationKind) {
                let root = self
                    .root
                    .borrow()
                    .clone()
                    .expect("root must be set before any invalidate_measure() fires");
                // The exact reentrant call the real crash took: reading the same collection's
                // children back, synchronously, from within relayout.
                let len = root.as_ui_element().visual_collection.to_vec().len();
                *self.observed_len_during_relayout.borrow_mut() = Some(len);
            }
        }

        let root = VerticalLayout::new();
        let root_erased: Rc<dyn UIElementExt> = root.clone();
        let child = native("a", size(10.0, 20.0));
        root.as_ui_element().visual_collection.add(child.clone());

        let observed_len_during_relayout = Rc::new(RefCell::new(None));
        let host = Rc::new(SynchronousRelayoutHost {
            root: RefCell::new(None),
            observed_len_during_relayout: Rc::clone(&observed_len_during_relayout),
        });
        *host.root.borrow_mut() = Some(Rc::clone(&root_erased));
        root.as_ui_element().set_invalidate_host(Some(host));

        // Must not panic with "already mutably borrowed".
        assert!(root.as_ui_element().visual_collection.remove(&child));

        assert_eq!(
            *observed_len_during_relayout.borrow(),
            Some(0),
            "the synchronous relayout must see the collection already updated (the removal must \
             be visible), not deadlock/panic on a still-held borrow"
        );
    }

    #[test]
    fn logical_and_visual_collections_keep_their_parent_relationships_separate() {
        let root = VerticalLayout::new();
        let root_erased: Rc<dyn UIElementExt> = root.clone();

        let visual_only = TextBlock::new();
        root.as_ui_element()
            .visual_collection
            .add(visual_only.clone());
        assert!(visual_only.parent().is_none());
        assert!(Rc::ptr_eq(
            &visual_only.visual_parent().expect("visual parent"),
            &root_erased
        ));

        let logical_child = TextBlock::new();
        root.children().add(logical_child.clone());
        assert!(Rc::ptr_eq(
            &logical_child.parent().expect("logical parent"),
            &root_erased
        ));
        assert!(Rc::ptr_eq(
            &logical_child.visual_parent().expect("visual parent"),
            &root_erased
        ));
    }

    #[test]
    fn dynamic_child_slot_reuses_rc_item_children_and_applies_source_order() {
        struct TestList(RefCell<Vec<Rc<String>>>);

        impl ListExt<String> for TestList {
            fn add(&self, item: Rc<String>) {
                self.0.borrow_mut().push(item);
            }
            fn insert(&self, index: usize, item: Rc<String>) {
                self.0.borrow_mut().insert(index, item);
            }
            fn remove(&self, item: &Rc<String>) -> bool {
                let mut items = self.0.borrow_mut();
                let Some(index) = items.iter().position(|current| Rc::ptr_eq(current, item)) else {
                    return false;
                };
                items.remove(index);
                true
            }
            fn remove_at(&self, index: usize) -> Rc<String> {
                self.0.borrow_mut().remove(index)
            }
            fn clear(&self) {
                self.0.borrow_mut().clear();
            }
            fn len(&self) -> usize {
                self.0.borrow().len()
            }
            fn is_empty(&self) -> bool {
                self.0.borrow().is_empty()
            }
            fn to_vec(&self) -> Vec<Rc<String>> {
                self.0.borrow().clone()
            }
        }

        let slot = DynamicChildSlot::<String>::default();
        let host = TestList(RefCell::new(Vec::new()));
        let leading = Rc::new("leading".to_owned());
        let trailing = Rc::new("trailing".to_owned());
        let first = Rc::new("first".to_owned());
        let second = Rc::new("second".to_owned());
        let renders = Cell::new(0);
        let first_subscription_dropped = Rc::new(Cell::new(false));
        let second_subscription_dropped = Rc::new(Cell::new(false));
        host.add(Rc::clone(&leading));
        host.add(Rc::clone(&trailing));

        slot.replace_rc_items(&host, 1, &[Rc::clone(&first), Rc::clone(&second)], |item| {
            renders.set(renders.get() + 1);
            let dropped = if Rc::ptr_eq(item, &first) {
                Rc::clone(&first_subscription_dropped)
            } else {
                Rc::clone(&second_subscription_dropped)
            };
            DynamicChild::with_subscriptions(
                Rc::new(format!("child:{item}")),
                vec![crate::reactive::Subscription::new(move || {
                    dropped.set(true)
                })],
            )
        });
        let original = host.to_vec();
        assert_eq!(renders.get(), 2);
        assert!(Rc::ptr_eq(&original[0], &leading));
        assert!(Rc::ptr_eq(&original[3], &trailing));

        slot.replace_rc_items(&host, 1, &[Rc::clone(&second), Rc::clone(&first)], |_| {
            panic!("an unchanged Rc item must reuse its child")
        });
        let reordered = host.to_vec();
        assert_eq!(renders.get(), 2);
        assert!(Rc::ptr_eq(&reordered[0], &leading));
        assert!(Rc::ptr_eq(&reordered[1], &original[2]));
        assert!(Rc::ptr_eq(&reordered[2], &original[1]));
        assert!(Rc::ptr_eq(&reordered[3], &trailing));

        slot.replace_rc_items(&host, 1, &[Rc::clone(&second)], |_| {
            panic!("a retained Rc item must not be rendered again")
        });
        assert!(first_subscription_dropped.get());
        assert!(!second_subscription_dropped.get());

        slot.replace_children(
            &host,
            1,
            vec![
                Rc::new("first-child".to_owned()),
                Rc::new("second-child".to_owned()),
            ],
        );
        assert_eq!(slot.len(), 2);
        assert_eq!(
            host.to_vec().len(),
            4,
            "the range occupies both grouped children"
        );
    }

    #[test]
    fn dynamic_child_slot_commits_only_after_a_concrete_change() {
        struct CountingHost {
            items: RefCell<Vec<Rc<String>>>,
            commits: Cell<usize>,
        }

        impl DynamicChildHost<String> for CountingHost {
            fn insert(&self, index: usize, item: Rc<String>) {
                self.items.borrow_mut().insert(index, item);
            }

            fn remove(&self, item: &Rc<String>) -> bool {
                let Some(index) = self
                    .items
                    .borrow()
                    .iter()
                    .position(|current| Rc::ptr_eq(current, item))
                else {
                    return false;
                };
                self.items.borrow_mut().remove(index);
                true
            }

            fn remove_at(&self, index: usize) -> Rc<String> {
                self.items.borrow_mut().remove(index)
            }

            fn commit_dynamic_update(&self) {
                self.commits.set(self.commits.get() + 1);
            }
        }

        let slot = DynamicChildSlot::<String>::default();
        let host = CountingHost {
            items: RefCell::new(Vec::new()),
            commits: Cell::new(0),
        };
        let item = Rc::new(String::from("stable"));

        slot.replace_rc_items(&host, 0, &[Rc::clone(&item)], |item| {
            DynamicChild::new(Rc::clone(item))
        });
        assert_eq!(host.commits.get(), 1);

        slot.replace_rc_items(&host, 0, &[Rc::clone(&item)], |_| {
            panic!("an unchanged concrete sequence must not render or commit")
        });
        assert_eq!(host.commits.get(), 1);

        let empty: [Rc<String>; 0] = [];
        slot.replace_rc_items(&host, 0, &empty, |_| {
            panic!("an empty replacement has no item to render")
        });
        assert_eq!(host.commits.get(), 2);
    }

    #[test]
    fn dynamic_child_slot_unchanged_and_appended_lists_stay_linear() {
        #[derive(Default)]
        struct OperationHost {
            items: RefCell<Vec<Rc<String>>>,
            operations: Cell<usize>,
            commits: Cell<usize>,
        }

        impl DynamicChildHost<String> for OperationHost {
            fn insert(&self, index: usize, item: Rc<String>) {
                self.operations.set(self.operations.get() + 1);
                self.items.borrow_mut().insert(index, item);
            }

            fn remove(&self, _item: &Rc<String>) -> bool {
                unreachable!("replace_at removes by index")
            }

            fn remove_at(&self, index: usize) -> Rc<String> {
                self.operations.set(self.operations.get() + 1);
                self.items.borrow_mut().remove(index)
            }

            fn commit_dynamic_update(&self) {
                self.commits.set(self.commits.get() + 1);
            }
        }

        const COUNT: usize = 1_000;
        let host = OperationHost::default();
        let slot = DynamicChildSlot::<String>::default();
        let mut items: Vec<_> = (0..COUNT).map(|index| Rc::new(index.to_string())).collect();
        let render = |item: &Rc<String>| DynamicChild::new(Rc::new(format!("child:{item}")));
        slot.replace_rc_items(&host, 0, &items, render);
        let before: Vec<_> = host.items.borrow().iter().map(Rc::clone).collect();
        host.operations.set(0);
        host.commits.set(0);

        CHILD_COMPARISONS.with(|comparisons| comparisons.set(0));
        slot.replace_rc_items(&host, 0, &items, |_| {
            panic!("an unchanged list must not render")
        });
        assert!(CHILD_COMPARISONS.with(Cell::get) <= COUNT);
        assert_eq!(host.operations.get(), 0);
        assert_eq!(host.commits.get(), 0);

        items.push(Rc::new("appended".to_owned()));
        CHILD_COMPARISONS.with(|comparisons| comparisons.set(0));
        slot.replace_rc_items(&host, 0, &items, render);
        assert!(CHILD_COMPARISONS.with(Cell::get) <= 2 * COUNT);
        assert_eq!(host.operations.get(), 1);
        assert_eq!(host.commits.get(), 1);
        let after = host.items.borrow();
        assert_eq!(after.len(), COUNT + 1);
        assert!(
            before
                .iter()
                .zip(after.iter())
                .all(|(previous, next)| Rc::ptr_eq(previous, next))
        );
    }

    #[test]
    fn dynamic_child_slot_moves_retained_children_without_double_insertion() {
        // Mirrors a real parent collection: a child can be attached at most once.
        struct UniqueHost(RefCell<Vec<Rc<String>>>);

        impl DynamicChildHost<String> for UniqueHost {
            fn insert(&self, index: usize, item: Rc<String>) {
                assert!(
                    !self
                        .0
                        .borrow()
                        .iter()
                        .any(|current| Rc::ptr_eq(current, &item)),
                    "{item} inserted while still attached"
                );
                self.0.borrow_mut().insert(index, item);
            }

            fn remove(&self, item: &Rc<String>) -> bool {
                let index = self
                    .0
                    .borrow()
                    .iter()
                    .position(|current| Rc::ptr_eq(current, item));
                index
                    .map(|index| self.0.borrow_mut().remove(index))
                    .is_some()
            }

            fn remove_at(&self, index: usize) -> Rc<String> {
                self.0.borrow_mut().remove(index)
            }
        }

        let host = UniqueHost(RefCell::new(vec![
            Rc::new("leading".to_owned()),
            Rc::new("trailing".to_owned()),
        ]));
        let slot = DynamicChildSlot::<String>::default();
        let items: Vec<_> = ["a", "b", "c", "d"]
            .into_iter()
            .map(|label| Rc::new(label.to_owned()))
            .collect();
        let renders = Cell::new(0);
        let render = |item: &Rc<String>| {
            renders.set(renders.get() + 1);
            DynamicChild::new(Rc::new(format!("child:{item}")))
        };
        let labels = || {
            host.0
                .borrow()
                .iter()
                .map(|child| child.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        let pick = |indices: &[usize]| {
            indices
                .iter()
                .map(|index| Rc::clone(&items[*index]))
                .collect::<Vec<_>>()
        };

        slot.replace_rc_items(&host, 1, &pick(&[0, 1, 2, 3]), render);
        let retained_c = Rc::clone(&host.0.borrow()[3]);
        slot.replace_rc_items(&host, 1, &pick(&[0, 2, 3]), render);
        assert_eq!(
            labels(),
            ["leading", "child:a", "child:c", "child:d", "trailing"]
        );
        slot.replace_rc_items(&host, 1, &pick(&[3, 0, 2]), render);
        assert_eq!(
            labels(),
            ["leading", "child:d", "child:a", "child:c", "trailing"]
        );
        slot.replace_rc_items(&host, 1, &pick(&[2, 1, 3]), render);
        assert_eq!(
            labels(),
            ["leading", "child:c", "child:b", "child:d", "trailing"]
        );
        assert_eq!(renders.get(), 5, "only the re-added item renders again");
        assert!(Rc::ptr_eq(&retained_c, &host.0.borrow()[1]));
        assert_eq!(slot.len(), 3);
    }

    #[test]
    fn rf11_reflow_intent_is_recorded_once_per_effective_structural_mutation() {
        let fx = ReflowFixture::new(&["a", "b", "c"]);
        let b = fx.item(1);
        let records = || fx.host.runtime.layout_reflow_intent_records();
        let animation = crate::ui::Animation::linear(std::time::Duration::from_millis(100));

        crate::ui::with_animation(animation, || {
            let start = records();
            assert!(crate::ui::begin_exit(&b));
            assert_eq!(
                records(),
                start + 1,
                "begin_exit moves B out of layout once"
            );
            assert!(!crate::ui::begin_exit(&b));
            assert!(fx.children.remove(&b), "logical removal still succeeds");
            assert_eq!(
                records(),
                start + 1,
                "duplicate exit/logical removal adds nothing"
            );

            let stranger = reflow_leaf("stranger");
            assert!(!fx.children.remove(&stranger));
            assert!(!fx.root.as_ui_element().visual_collection.remove(&stranger));
            assert_eq!(records(), start + 1, "a failed remove is a no-op");

            assert!(crate::ui::finish_exit(&b));
            assert_eq!(records(), start + 1, "exit completion is cleanup");
        });

        // A hosted container whose own children are torn down records nothing.
        let container = crate::ui::VerticalLayout::new();
        container.children().add(reflow_leaf("inner"));
        let container: Rc<dyn UIElementExt> = container;
        fx.children.add(Rc::clone(&container));
        let before = records();
        crate::ui::with_animation(animation, || crate::ui::unmount_subtree(&container));
        assert_eq!(
            records(),
            before,
            "owner unmount never records reflow intent"
        );

        // A dynamic slot's insert is structural; its clear is teardown.
        let slot = DynamicChildSlot::<dyn UIElementExt>::default();
        let dynamic = crate::ui::VerticalLayout::new();
        dynamic.children().add(reflow_leaf("dynamic-inner"));
        let dynamic: Rc<dyn UIElementExt> = dynamic;
        let before = records();
        crate::ui::with_animation(animation, || {
            slot.replace_children(&fx.children, 3, vec![Rc::clone(&dynamic)])
        });
        assert_eq!(records(), before + 1);
        crate::ui::with_animation(animation, || slot.clear());
        assert_eq!(records(), before + 1, "DynamicChildSlot::clear is teardown");

        // Clearing an empty collection changes nothing.
        let empty = crate::ui::VerticalLayout::new();
        let empty: Rc<dyn UIElementExt> = empty;
        fx.children.add(Rc::clone(&empty));
        let before = records();
        empty.as_ui_element().visual_collection.clear();
        assert_eq!(records(), before);
    }
}
