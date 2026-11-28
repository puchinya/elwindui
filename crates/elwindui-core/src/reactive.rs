/// Owns a registration with a generated `PropertyChanged` event.
///
/// Generated views keep these handles for as long as they display a value.  Dropping the handle
/// removes the callback, which keeps a long-lived viewmodel from accumulating dead observers when
/// a dynamic view region is replaced.
pub struct Subscription {
    cancel: Option<Box<dyn FnOnce()>>,
}

impl Subscription {
    pub fn new(cancel: impl FnOnce() + 'static) -> Self {
        Self {
            cancel: Some(Box::new(cancel)),
        }
    }

    /// Explicitly removes the callback before this handle is dropped.
    pub fn cancel(mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel();
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel();
        }
    }
}

/// Common interface for a type with a generated `PropertyChanged` event (currently only
/// `viewmodel`, docs/design/runtime/state_management_design.md) — identifies the changed property by name (`&'static str`) rather
/// than a per-viewmodel-generated enum. This exists specifically for `#[bindable]` fields
/// (docs/design/runtime/state_management_design.md): a `component` written via `#[elwindui::component]` + `body: view! { .. }` (or a
/// DSL `view` referencing a `viewmodel` declared elsewhere) is parsed by a *separate* macro
/// invocation / file from whatever declares the concrete viewmodel type, so it never has a name
/// for that type's own generated `XProperty` enum to write a match arm against. A property *name*
/// needs no such type knowledge — `#[component]`'s own codegen already knows every `vm.<field>`
/// path referenced in its view body (that's what it parsed), so it can match on the name directly.
///
/// This is the Rust-without-KeyPaths answer to "which property changed": a literal KeyPath
/// (`fn(&T) -> V` or similar) would still require naming the concrete type `T`, which is exactly
/// the cross-macro-invocation knowledge that isn't available here — so identity-by-name is used
/// instead of identity-by-typed-accessor.
///
/// Every call site is against a statically-known concrete type (never `dyn ObservableExt`), so
/// this does not reintroduce the dynamic dispatch that `docs/design/runtime/state_management_design.md`
/// deliberately avoids — it's a marker/protocol trait, not a type-erasure mechanism.
pub trait ObservableExt {
    fn subscribe_property_changed(&self, f: impl Fn(&'static str) + 'static) -> Subscription;
}

/// Autoref dispatch for a `for` item's generated observer: `for` accepts any `Rc<T>`, so whether
/// `T` publishes changes is only known once the item type is, not when codegen runs.
/// `(&ItemObservation(item)).observe_item(..)` selects `ObservableItem` for an `ObservableExt` item
/// and otherwise autorefs once more into `PlainItem`, which never subscribes.
#[doc(hidden)]
pub struct ItemObservation<'a, T: ?Sized>(pub &'a T);

#[doc(hidden)]
pub trait ObservableItem {
    fn observe_item(&self, f: impl Fn(&'static str) + 'static) -> Option<Subscription>;
}

impl<T: ObservableExt + ?Sized> ObservableItem for ItemObservation<'_, T> {
    fn observe_item(&self, f: impl Fn(&'static str) + 'static) -> Option<Subscription> {
        Some(self.0.subscribe_property_changed(f))
    }
}

#[doc(hidden)]
pub trait PlainItem {
    fn observe_item(&self, _f: impl Fn(&'static str) + 'static) -> Option<Subscription> {
        None
    }
}

impl<T: ?Sized> PlainItem for &ItemObservation<'_, T> {}

/// Autoref dispatch for an `if let` / `match` binding's value (Issue #138): an `Rc<T>` payload is an
/// owner, bound into its [`OwnerSlot`] (identity-checked, observed when `T: ObservableExt`); any other
/// payload is a plain value, which has no identity to compare, so the slot is cleared and the change
/// is always reported. `(&BindingValue(&value)).rebind_slot(&slot, subscribe)`.
#[doc(hidden)]
pub struct BindingValue<'a, T: ?Sized>(pub &'a T);

#[doc(hidden)]
pub trait RcBinding {
    type Owner: ?Sized;
    fn rebind_slot(
        &self,
        slot: &OwnerSlot,
        subscribe: impl FnOnce(&Self::Owner, OwnerSlotToken) -> Option<Subscription>,
    ) -> bool;
}

impl<T: ?Sized + 'static> RcBinding for BindingValue<'_, std::rc::Rc<T>> {
    type Owner = T;
    fn rebind_slot(
        &self,
        slot: &OwnerSlot,
        subscribe: impl FnOnce(&T, OwnerSlotToken) -> Option<Subscription>,
    ) -> bool {
        slot.rebind(Some(self.0), subscribe)
    }
}

#[doc(hidden)]
pub trait PlainBinding {
    fn rebind_slot(
        &self,
        slot: &OwnerSlot,
        _subscribe: impl FnOnce(&(), OwnerSlotToken) -> Option<Subscription>,
    ) -> bool {
        slot.clear();
        true
    }
}

impl<T: ?Sized> PlainBinding for &BindingValue<'_, T> {}

/// The process-wide shared instance of a `#[elwindui::store]` type.
///
/// `#[elwindui::store]` implements this alongside its inherent `instance()`. A `view!` owner path
/// written as `Type::instance().property` (`docs/specs/dsl_spec.md` §3/§9) is lowered through
/// `<Type as StoreInstance>::instance()`, so naming a type that is not a store is an ordinary
/// "trait not implemented" compile error — the DSL never decides store-ness from a type name.
pub trait StoreInstance: 'static {
    /// Returns the shared instance, constructing it on first access.
    fn instance() -> std::rc::Rc<Self>;
}

/// Identifies the binding an [`OwnerSlot`] held when a listener was registered.
///
/// A listener captures the token current at registration time and checks
/// [`OwnerSlot::is_current`] before acting, so a notification from an owner the slot has already
/// let go of is ignored even if it is delivered after the switch (Issue #138).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerSlotToken(u64);

/// A replaceable observation of one owner whose identity can change while a view is alive: an
/// `#[environment]` field's value, an intermediate property in a nested owner path, or an
/// `if let`/`match` binding (`docs/design/tools/observable_reference_design.md`).
///
/// The slot keeps the bound `Rc` alive (so its address can never be reused by another object while
/// the slot compares against it) and owns the single property-change subscription on it. Generated
/// views own their slots; observers capture only a weak handle to the view, so no slot ever forms a
/// reference cycle with the owner it observes.
#[doc(hidden)]
#[derive(Default)]
pub struct OwnerSlot {
    identity: std::cell::Cell<Option<*const ()>>,
    owner: std::cell::RefCell<Option<Box<dyn std::any::Any>>>,
    generation: std::cell::Cell<u64>,
    subscription: std::cell::RefCell<Option<Subscription>>,
    rebinding: std::cell::Cell<bool>,
}

/// Marks an [`OwnerSlot`] as being re-bound until dropped; see [`OwnerSlot::begin_rebind`].
#[doc(hidden)]
pub struct OwnerSlotRebindGuard<'a>(&'a OwnerSlot);

impl Drop for OwnerSlotRebindGuard<'_> {
    fn drop(&mut self) {
        self.0.rebinding.set(false);
    }
}

impl OwnerSlot {
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the slot to `owner` (or to nothing for `None`). Returns `true` when the identity
    /// changed, in which case the caller re-synchronizes everything that reads through this owner.
    ///
    /// On a change the order is fixed: the token is advanced (so in-flight notifications from the
    /// old owner become stale), the old subscription is cancelled, then `subscribe` is called for
    /// the new owner with the new token. No `RefCell` borrow is held while the old subscription is
    /// dropped or while `subscribe` runs, so either may re-enter this slot. Rebinding to the same
    /// `Rc` (pointer equality) does nothing and returns `false`.
    pub fn rebind<T: ?Sized + 'static>(
        &self,
        owner: Option<&std::rc::Rc<T>>,
        subscribe: impl FnOnce(&T, OwnerSlotToken) -> Option<Subscription>,
    ) -> bool {
        let identity = owner.map(|owner| std::rc::Rc::as_ptr(owner) as *const ());
        if identity == self.identity.get() {
            return false;
        }
        self.generation.set(self.generation.get().wrapping_add(1));
        let token = OwnerSlotToken(self.generation.get());
        let previous_subscription = self.subscription.borrow_mut().take();
        drop(previous_subscription);
        self.identity.set(identity);
        let previous_owner = self.owner.borrow_mut().take();
        drop(previous_owner);
        if let Some(owner) = owner {
            *self.owner.borrow_mut() = Some(Box::new(std::rc::Rc::clone(owner)));
            let subscription = subscribe(owner, token);
            if self.generation.get() == token.0 {
                *self.subscription.borrow_mut() = subscription;
            }
        }
        true
    }

    /// Unbinds the slot (cancelling its subscription). Returns `true` if it was bound.
    pub fn clear(&self) -> bool {
        self.rebind::<()>(None, |_, _| None)
    }

    /// Whether `token` still names the slot's current binding.
    pub fn is_current(&self, token: OwnerSlotToken) -> bool {
        self.generation.get() == token.0
    }

    /// Whether the slot is currently bound to an owner.
    pub fn is_bound(&self) -> bool {
        self.identity.get().is_some()
    }

    /// Starts a generated rebind pass, or returns `None` if one is already running on this slot.
    /// A rebind re-synchronizes dependents, which can refresh the dynamic region that triggered the
    /// rebind in the first place; the guard turns that re-entry into a no-op.
    pub fn begin_rebind(&self) -> Option<OwnerSlotRebindGuard<'_>> {
        if self.rebinding.replace(true) {
            None
        } else {
            Some(OwnerSlotRebindGuard(self))
        }
    }

    /// The token of the current binding.
    pub fn token(&self) -> OwnerSlotToken {
        OwnerSlotToken(self.generation.get())
    }
}

/// Issue #166: a generated Component embedded as another Component's `base` value has no `Rc` of
/// its own type, so it cannot install its own property-change subscription. The outermost
/// Component (which does observe its `base` by name) relays every notification down the chain
/// through this hook, and each embedded level re-syncs its own view bindings and dynamic regions.
#[doc(hidden)]
pub trait EmbeddedViewSync {
    fn __elwindui_embedded_property_changed(&self, property: &'static str);

    /// Mounts this level as the embedding level's `base`. An embedded generated Component does not
    /// mount itself from its own `on_constructed` (it has no `Rc` of its own type yet); the
    /// embedding level calls this from its own `mount`, first recording `handle` — the weak handle
    /// through which this level reaches itself from the outermost Component's `Rc` — so every
    /// callback this level builds while mounting (dynamic-region item wiring, lazily materialized
    /// branch wiring) can address it without a strong reference to the owner. A level that is
    /// already mounted is left as is.
    fn __elwindui_mount_as_base(
        &self,
        handle: Option<WeakEmbeddedHandle<Self>>,
        environment: crate::environment::EnvironmentContext,
    ) where
        Self: Sized;

    /// Installs this embedded level's own view wiring (event handlers, two-way bindings) and its
    /// unmount hooks through `this`, a handle to it projected out of the outermost Component's
    /// `Rc`, then continues with its own embedded base. Called after the embedding level's own
    /// wiring and unmount hooks, so unmount runs from the most-derived level down to the base.
    fn __elwindui_wire_embedded(&self, this: EmbeddedHandle<Self>)
    where
        Self: Sized;

    /// Installs this embedded level's own subscriptions (bindable owners, Environment, semantic
    /// brushes, `on_update`) and runs its `on_mount`, after its own embedded base did the same, so
    /// `on_mount` runs from the base up to the most-derived level.
    fn __elwindui_mount_embedded(&self, this: EmbeddedHandle<Self>)
    where
        Self: Sized;

    /// How many children this level and every level below it currently place at the front of the
    /// shared root content collection. A further-derived level's root-direct dynamic regions
    /// start after this prefix.
    fn __elwindui_root_content_span(&self) -> usize;
}

/// A callback owner captured by generated view wiring. Event handlers, two-way bindings and
/// subscriptions are stored on widgets the owner itself keeps alive, so they capture only the
/// weak form and upgrade it when they run (issue #166: no `owner -> child -> handler -> owner`
/// cycle). Implemented for `Rc<T>` (a standalone Component) and [`EmbeddedHandle`] (a Component
/// embedded as another one's `base`).
#[doc(hidden)]
pub trait WiringOwner {
    type Weak: WiringWeak<Strong = Self> + 'static;
    fn downgrade_wiring(&self) -> Self::Weak;
}

#[doc(hidden)]
pub trait WiringWeak {
    type Strong;
    fn upgrade_wiring(&self) -> Option<Self::Strong>;
}

impl<T: ?Sized + 'static> WiringOwner for std::rc::Rc<T> {
    type Weak = std::rc::Weak<T>;
    fn downgrade_wiring(&self) -> Self::Weak {
        std::rc::Rc::downgrade(self)
    }
}

impl<T: ?Sized + 'static> WiringWeak for std::rc::Weak<T> {
    type Strong = std::rc::Rc<T>;
    fn upgrade_wiring(&self) -> Option<Self::Strong> {
        self.upgrade()
    }
}

impl<T: ?Sized + 'static> WiringOwner for EmbeddedHandle<T> {
    type Weak = WeakEmbeddedHandle<T>;
    fn downgrade_wiring(&self) -> Self::Weak {
        WeakEmbeddedHandle {
            owner: std::rc::Rc::downgrade(&self.owner),
            project: std::rc::Rc::clone(&self.project),
        }
    }
}

/// The weak form of [`EmbeddedHandle`]: it does not keep the outermost owner alive.
#[doc(hidden)]
pub struct WeakEmbeddedHandle<T: ?Sized + 'static> {
    owner: std::rc::Weak<dyn std::any::Any>,
    project: std::rc::Rc<dyn Fn(&dyn std::any::Any) -> &T>,
}

impl<T: ?Sized + 'static> Clone for WeakEmbeddedHandle<T> {
    fn clone(&self) -> Self {
        Self {
            owner: self.owner.clone(),
            project: std::rc::Rc::clone(&self.project),
        }
    }
}

impl<T: ?Sized + 'static> WiringWeak for WeakEmbeddedHandle<T> {
    type Strong = EmbeddedHandle<T>;
    fn upgrade_wiring(&self) -> Option<Self::Strong> {
        Some(EmbeddedHandle {
            owner: self.owner.upgrade()?,
            project: std::rc::Rc::clone(&self.project),
        })
    }
}

/// A strong, cloneable handle to a value embedded inside an `Rc`-owned outer value: the owner
/// `Rc` plus a projection to the embedded part. It dereferences to the embedded value, so
/// generated wiring written against `this: Rc<Self>` (method calls, `&*this`, [`WiringOwner`])
/// works unchanged for an embedded `base`. Generated code only holds it for the duration of a
/// call; stored callbacks hold its [`WeakEmbeddedHandle`] form.
#[doc(hidden)]
pub struct EmbeddedHandle<T: ?Sized + 'static> {
    owner: std::rc::Rc<dyn std::any::Any>,
    project: std::rc::Rc<dyn Fn(&dyn std::any::Any) -> &T>,
}

impl<T: 'static> EmbeddedHandle<T> {
    pub fn new(owner: std::rc::Rc<T>) -> Self {
        Self {
            owner,
            project: std::rc::Rc::new(|owner: &dyn std::any::Any| {
                owner
                    .downcast_ref::<T>()
                    .expect("EmbeddedHandle: owner type is fixed at construction")
            }),
        }
    }
}

impl<T: ?Sized + 'static> EmbeddedHandle<T> {
    pub fn map<U: ?Sized + 'static>(
        &self,
        f: impl for<'a> Fn(&'a T) -> &'a U + 'static,
    ) -> EmbeddedHandle<U> {
        let project = std::rc::Rc::clone(&self.project);
        EmbeddedHandle {
            owner: std::rc::Rc::clone(&self.owner),
            project: std::rc::Rc::new(move |owner: &dyn std::any::Any| f(project(owner))),
        }
    }
}

impl<T: ?Sized + 'static> Clone for EmbeddedHandle<T> {
    fn clone(&self) -> Self {
        Self {
            owner: std::rc::Rc::clone(&self.owner),
            project: std::rc::Rc::clone(&self.project),
        }
    }
}

/// Mirrors `Rc<T>: AsRef<T>`, which generated code also uses on `this`.
impl<T: ?Sized + 'static> AsRef<T> for EmbeddedHandle<T> {
    fn as_ref(&self) -> &T {
        self
    }
}

impl<T: ?Sized + 'static> std::ops::Deref for EmbeddedHandle<T> {
    type Target = T;
    fn deref(&self) -> &T {
        (self.project)(&*self.owner)
    }
}

/// Autoref dispatch for [`EmbeddedViewSync`], mirroring [`ItemObservation`]:
/// `(&EmbeddedNotify(base)).notify_embedded(..)` relays to a generated base and is a no-op for a
/// hand-written/builtin base.
#[doc(hidden)]
pub struct EmbeddedNotify<'a, T: ?Sized>(pub &'a T);

#[doc(hidden)]
pub trait EmbeddedNotifyForward<T: ?Sized + 'static> {
    fn notify_embedded(&self, property: &'static str);
    fn mount_as_base(
        &self,
        handle: Option<WeakEmbeddedHandle<T>>,
        environment: crate::environment::EnvironmentContext,
    );
    fn wire_embedded(&self, this: EmbeddedHandle<T>);
    fn mount_embedded(&self, this: EmbeddedHandle<T>);
    fn embedded_span(&self) -> usize;
}

impl<T: EmbeddedViewSync + 'static> EmbeddedNotifyForward<T> for EmbeddedNotify<'_, T> {
    fn notify_embedded(&self, property: &'static str) {
        self.0.__elwindui_embedded_property_changed(property);
    }
    fn mount_as_base(
        &self,
        handle: Option<WeakEmbeddedHandle<T>>,
        environment: crate::environment::EnvironmentContext,
    ) {
        self.0.__elwindui_mount_as_base(handle, environment);
    }
    fn wire_embedded(&self, this: EmbeddedHandle<T>) {
        self.0.__elwindui_wire_embedded(this);
    }
    fn mount_embedded(&self, this: EmbeddedHandle<T>) {
        self.0.__elwindui_mount_embedded(this);
    }
    fn embedded_span(&self) -> usize {
        self.0.__elwindui_root_content_span()
    }
}

#[doc(hidden)]
pub trait EmbeddedNotifyIgnore<T: ?Sized + 'static> {
    fn notify_embedded(&self, _property: &'static str) {}
    fn mount_as_base(
        &self,
        _handle: Option<WeakEmbeddedHandle<T>>,
        _environment: crate::environment::EnvironmentContext,
    ) {
    }
    fn wire_embedded(&self, _this: EmbeddedHandle<T>) {}
    fn mount_embedded(&self, _this: EmbeddedHandle<T>) {}
    fn embedded_span(&self) -> usize {
        0
    }
}

impl<T: ?Sized + 'static> EmbeddedNotifyIgnore<T> for &EmbeddedNotify<'_, T> {}

/// The value of a `#[async_computed]` field — what its generated getter returns instead of the
/// bare declared type `T`. See docs/design/runtime/state_management_design.md "Async work",
/// docs/specs/dsl_spec.md §3 "`viewmodel`と`store`:宣言構文".
///
/// `Failed(String)` rather than a generic `AsyncComputed<T, E>`: matches this codebase's existing
/// stringly-typed-error idiom at API boundaries (e.g. `elwindui::InitError`, `validate::validate`'s
/// `Vec<String>`), and avoids forcing a second type parameter into every `#[async_computed]`
/// field's inference. Generated codegen builds this by `.to_string()`-ing whatever `E: Display`
/// the field's `expr` produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsyncComputed<T> {
    /// No recompute has completed yet — the field's initial state before its first spawn resolves,
    /// or (transiently) while a supersede is in flight if the caller re-reads before it resolves.
    Loading,
    /// The most recent non-superseded recompute completed successfully.
    Ready(T),
    /// The most recent non-superseded recompute completed with an error, stringified via
    /// `E: Display`.
    Failed(String),
}

impl<T> Default for AsyncComputed<T> {
    fn default() -> Self {
        AsyncComputed::Loading
    }
}

#[cfg(test)]
mod tests {
    use super::{ObservableExt, OwnerSlot, Subscription};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[test]
    fn subscription_cancels_once_on_drop() {
        let calls = Rc::new(Cell::new(0));
        {
            let calls_for_cancel = calls.clone();
            let _subscription =
                Subscription::new(move || calls_for_cancel.set(calls_for_cancel.get() + 1));
            assert_eq!(calls.get(), 0);
        }
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn explicit_cancel_does_not_run_twice() {
        let calls = Rc::new(Cell::new(0));
        let calls_for_cancel = calls.clone();
        Subscription::new(move || calls_for_cancel.set(calls_for_cancel.get() + 1)).cancel();
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn repeated_generated_style_subscriptions_remove_registry_entries() {
        type HandlerEntry = (Rc<Cell<bool>>, Rc<dyn Fn()>);

        let handlers = Rc::new(RefCell::new(Vec::<HandlerEntry>::new()));
        for _ in 0..64 {
            let active = Rc::new(Cell::new(true));
            handlers.borrow_mut().push((active.clone(), Rc::new(|| {})));
            let weak_handlers = Rc::downgrade(&handlers);
            let subscription = Subscription::new(move || {
                active.set(false);
                if let Some(handlers) = weak_handlers.upgrade() {
                    handlers
                        .borrow_mut()
                        .retain(|(registered, _)| !Rc::ptr_eq(registered, &active));
                }
            });

            assert_eq!(handlers.borrow().len(), 1);
            drop(subscription);
            assert!(handlers.borrow().is_empty());
        }
        assert_eq!(Rc::strong_count(&handlers), 1);
    }

    /// A minimal observable owner whose listeners are counted, for `OwnerSlot` lifecycle tests.
    #[derive(Default)]
    struct CountingOwner {
        listeners: Rc<RefCell<Vec<Rc<dyn Fn(&'static str)>>>>,
    }

    impl CountingOwner {
        fn notify(&self, property: &'static str) {
            let snapshot = self.listeners.borrow().clone();
            for listener in snapshot {
                listener(property);
            }
        }
    }

    impl ObservableExt for CountingOwner {
        fn subscribe_property_changed(&self, f: impl Fn(&'static str) + 'static) -> Subscription {
            let listener: Rc<dyn Fn(&'static str)> = Rc::new(f);
            self.listeners.borrow_mut().push(listener.clone());
            let listeners = Rc::downgrade(&self.listeners);
            Subscription::new(move || {
                if let Some(listeners) = listeners.upgrade() {
                    listeners
                        .borrow_mut()
                        .retain(|registered| !Rc::ptr_eq(registered, &listener));
                }
            })
        }
    }

    fn observe(
        slot: &Rc<OwnerSlot>,
        owner: &Rc<CountingOwner>,
        seen: &Rc<RefCell<Vec<&'static str>>>,
    ) -> bool {
        let weak_slot = Rc::downgrade(slot);
        let seen = seen.clone();
        slot.rebind(Some(owner), move |owner, token| {
            Some(owner.subscribe_property_changed(move |property| {
                if weak_slot
                    .upgrade()
                    .is_some_and(|slot| slot.is_current(token))
                {
                    seen.borrow_mut().push(property);
                }
            }))
        })
    }

    #[test]
    fn owner_slot_moves_its_subscription_to_the_new_owner() {
        let slot = Rc::new(OwnerSlot::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let a = Rc::new(CountingOwner::default());
        let b = Rc::new(CountingOwner::default());

        assert!(observe(&slot, &a, &seen));
        assert_eq!(a.listeners.borrow().len(), 1);
        a.notify("count");
        assert_eq!(*seen.borrow(), ["count"]);

        assert!(observe(&slot, &b, &seen));
        assert_eq!(
            a.listeners.borrow().len(),
            0,
            "old owner must be unsubscribed"
        );
        assert_eq!(b.listeners.borrow().len(), 1);
        a.notify("count");
        b.notify("title");
        assert_eq!(*seen.borrow(), ["count", "title"]);
    }

    #[test]
    fn owner_slot_rebinding_the_same_rc_is_a_no_op() {
        let slot = Rc::new(OwnerSlot::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let a = Rc::new(CountingOwner::default());
        assert!(observe(&slot, &a, &seen));
        let token = slot.token();
        assert!(!observe(&slot, &a, &seen));
        assert_eq!(slot.token(), token);
        assert_eq!(a.listeners.borrow().len(), 1);
    }

    #[test]
    fn owner_slot_ignores_a_listener_registered_for_a_previous_binding() {
        let slot = Rc::new(OwnerSlot::new());
        let a = Rc::new(CountingOwner::default());
        let b = Rc::new(CountingOwner::default());
        let fired = Rc::new(Cell::new(0));
        slot.rebind(Some(&a), |_, _| None);
        let stale = slot.token();
        slot.rebind(Some(&b), |_, _| None);
        assert!(!slot.is_current(stale));
        assert!(slot.is_current(slot.token()));
        if slot.is_current(stale) {
            fired.set(fired.get() + 1);
        }
        assert_eq!(fired.get(), 0);
    }

    #[test]
    fn owner_slot_clear_releases_the_owner_and_its_subscription() {
        let slot = Rc::new(OwnerSlot::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let a = Rc::new(CountingOwner::default());
        observe(&slot, &a, &seen);
        assert_eq!(
            Rc::strong_count(&a),
            2,
            "the slot keeps the bound owner alive"
        );
        assert!(slot.clear());
        assert!(!slot.is_bound());
        assert_eq!(Rc::strong_count(&a), 1);
        assert_eq!(a.listeners.borrow().len(), 0);
        assert!(!slot.clear());
    }

    #[test]
    fn owner_slot_subscribe_may_reenter_the_slot() {
        let slot = Rc::new(OwnerSlot::new());
        let a = Rc::new(CountingOwner::default());
        let reentrant = slot.clone();
        slot.rebind(Some(&a), move |_, token| {
            assert!(reentrant.is_current(token));
            assert!(reentrant.is_bound());
            None
        });
    }

    #[test]
    fn owner_slot_dropping_releases_the_subscription() {
        let a = Rc::new(CountingOwner::default());
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let slot = Rc::new(OwnerSlot::new());
            observe(&slot, &a, &seen);
            assert_eq!(a.listeners.borrow().len(), 1);
        }
        assert_eq!(a.listeners.borrow().len(), 0);
        assert_eq!(Rc::strong_count(&a), 1);
    }

    #[test]
    fn binding_value_dispatches_rc_payloads_to_the_slot_and_plain_values_to_always_changed() {
        use super::{BindingValue, PlainBinding as _, RcBinding as _};
        let slot = OwnerSlot::new();
        let a = Rc::new(CountingOwner::default());
        assert!((&BindingValue(&a)).rebind_slot(&slot, |_, _| None));
        assert!(!(&BindingValue(&a)).rebind_slot(&slot, |_, _| None));
        assert!(slot.is_bound());
        let text = String::from("plain");
        assert!((&BindingValue(&text)).rebind_slot(&slot, |_, _| None));
        assert!((&BindingValue(&text)).rebind_slot(&slot, |_, _| None));
        assert!(!slot.is_bound());
    }
}
