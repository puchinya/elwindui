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

type RowCallbacks = std::collections::BTreeMap<(usize, u64), std::rc::Rc<dyn Fn()>>;

/// The live `for` rows of one view that read values from outside the row (Issue #422). Generated
/// code numbers those reads; a row subscribes the update of one attribute under its number, and the
/// view notifies the numbers a change concerns. The row owns the returned [`Subscription`], so
/// nothing here outlives it, and the subscription does not keep the view alive.
#[doc(hidden)]
#[derive(Default)]
pub struct RowObservers {
    callbacks: std::rc::Rc<std::cell::RefCell<RowCallbacks>>,
    next_key: std::cell::Cell<u64>,
    revisions: std::cell::RefCell<std::collections::BTreeMap<usize, u64>>,
    /// Counts the changes that concerned every read.
    all_revision: std::cell::Cell<u64>,
    /// The reads notified since the last region pass (`repeat_notified`).
    notified: std::cell::RefCell<std::collections::BTreeSet<usize>>,
}

impl RowObservers {
    pub fn subscribe(&self, read: usize, update: std::rc::Rc<dyn Fn()>) -> Subscription {
        let key = (read, self.next_key.get());
        self.next_key.set(key.1 + 1);
        self.callbacks.borrow_mut().insert(key, update);
        let callbacks = std::rc::Rc::downgrade(&self.callbacks);
        Subscription::new(move || {
            // The callback is dropped after the borrow ends: it owns row values.
            let removed = callbacks
                .upgrade()
                .and_then(|callbacks| callbacks.borrow_mut().remove(&key));
            drop(removed);
        })
    }

    /// A number that grows whenever `read` is notified. A region compares it to tell whether its
    /// collection may have changed since its rows were built.
    pub fn revision(&self, read: usize) -> u64 {
        let own = self.revisions.borrow().get(&read).copied().unwrap_or(0);
        self.all_revision.get() + own
    }

    /// Updates every row that reads one of `reads`.
    pub fn notify(&self, reads: &[usize]) {
        {
            let mut revisions = self.revisions.borrow_mut();
            for read in reads {
                *revisions.entry(*read).or_default() += 1;
            }
        }
        self.mark_notified(reads);
        self.run(|read| reads.contains(&read));
    }

    /// Keeps `reads` for the next `repeat_notified` without updating a row.
    pub fn mark_notified(&self, reads: &[usize]) {
        self.notified.borrow_mut().extend(reads);
    }

    /// Before a region pass. A row that was being built when one of its reads was notified had no
    /// subscription yet, so a pass that repeats an earlier one updates the rows again.
    pub fn repeat_notified(&self, repeated: bool) {
        let notified = self.notified.take();
        if repeated && !notified.is_empty() {
            self.run(|read| notified.contains(&read));
        }
    }

    /// For a view that may have missed changes.
    pub fn notify_all(&self) {
        self.all_revision.set(self.all_revision.get() + 1);
        self.run(|_| true);
    }

    /// An update may add or remove rows, so only the callbacks present at the start run, and one
    /// that is removed meanwhile does not.
    fn run(&self, selected: impl Fn(usize) -> bool) {
        let keys: Vec<_> = self
            .callbacks
            .borrow()
            .keys()
            .filter(|(read, _)| selected(*read))
            .copied()
            .collect();
        if keys.is_empty() {
            return;
        }
        with_region_updates(|| {
            for key in keys {
                let update = self.callbacks.borrow().get(&key).cloned();
                if let Some(update) = update {
                    update();
                }
            }
        });
    }
}

thread_local! {
    /// The region updates that the running notification of a view's rows asked for, once each.
    static PENDING_REGION_UPDATES: std::cell::RefCell<Option<Vec<RegionUpdate>>> =
        const { std::cell::RefCell::new(None) };
}

type RegionUpdate = (Option<usize>, std::rc::Rc<dyn Fn()>);

/// Runs `notify`, and then the region updates its rows asked for. A view's own regions are updated
/// together, so they are only once, whatever the number of rows that changed.
fn with_region_updates(notify: impl FnOnce()) {
    struct Batch(bool);
    impl Drop for Batch {
        fn drop(&mut self) {
            if self.0 {
                PENDING_REGION_UPDATES.take();
            }
        }
    }
    let outermost = PENDING_REGION_UPDATES.with(|pending| {
        let mut pending = pending.borrow_mut();
        let outermost = pending.is_none();
        pending.get_or_insert_with(Vec::new);
        outermost
    });
    let batch = Batch(outermost);
    notify();
    if outermost {
        std::mem::forget(batch);
        for (_, update) in PENDING_REGION_UPDATES.take().unwrap_or_default() {
            update();
        }
    }
}

/// The update of one region or attribute of a `for` row (Issue #468). The row observes what the
/// update reads before it builds any element, because an element may change that. A change that
/// arrives while the row is being built, or while the update runs, waits until that is done.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct RowUpdate(std::rc::Rc<RowUpdateState>);

#[derive(Default)]
struct RowUpdateState {
    update: std::cell::RefCell<Option<std::rc::Rc<dyn Fn()>>>,
    running: std::cell::Cell<bool>,
    again: std::cell::Cell<bool>,
}

impl RowUpdate {
    /// What the row's observers call.
    pub fn listener(&self) -> std::rc::Rc<dyn Fn()> {
        let this = self.clone();
        std::rc::Rc::new(move || this.run())
    }

    /// The row is ready for `update`, which builds the first content.
    pub fn start(&self, update: std::rc::Rc<dyn Fn()>) {
        *self.0.update.borrow_mut() = Some(update);
        self.run();
    }

    /// The row is ready for `update`, and already shows what it read when it was built.
    pub fn ready(&self, update: std::rc::Rc<dyn Fn()>) {
        *self.0.update.borrow_mut() = Some(update);
        if self.0.again.get() {
            self.run();
        }
    }

    fn run(&self) {
        struct Done<'a>(&'a std::cell::Cell<bool>);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        self.0.again.set(true);
        let update = self.0.update.borrow().clone();
        let Some(update) = update else { return };
        if self.0.running.replace(true) {
            return;
        }
        let _done = Done(&self.0.running);
        for _ in 0..RegionRefresh::MAX_PASSES {
            if !self.0.again.replace(false) {
                return;
            }
            update();
        }
        RegionRefresh::unsettled();
    }
}

/// Writes the elements of a region's rows into its host again, after an `if`/`match` in a row
/// selected another arm (Issue #468). The view, or the row, that owns the region owns this; what
/// is inside the region only holds a [`RegionUpdater`].
#[doc(hidden)]
#[derive(Default)]
pub struct RegionUpdateOwner(std::rc::Rc<std::cell::RefCell<Option<RegionUpdate>>>);

impl RegionUpdateOwner {
    /// `view` is the address of the view if `update` updates all of its regions.
    pub fn set(&self, view: Option<usize>, update: std::rc::Rc<dyn Fn()>) {
        *self.0.borrow_mut() = Some((view, update));
    }

    pub fn updater(&self) -> RegionUpdater {
        RegionUpdater(std::rc::Rc::downgrade(&self.0))
    }
}

#[doc(hidden)]
#[derive(Clone)]
pub struct RegionUpdater(std::rc::Weak<std::cell::RefCell<Option<RegionUpdate>>>);

impl RegionUpdater {
    /// Does nothing once the region is gone, or while it is still being built.
    pub fn run(&self) {
        let Some((view, update)) = self.0.upgrade().and_then(|owner| owner.borrow().clone()) else {
            return;
        };
        let deferred = PENDING_REGION_UPDATES.with(|pending| {
            let mut pending = pending.borrow_mut();
            let (Some(pending), true) = (pending.as_mut(), view.is_some()) else {
                return false;
            };
            if pending.iter().all(|(other, _)| *other != view) {
                pending.push((view, std::rc::Rc::clone(&update)));
            }
            true
        });
        if !deferred {
            update();
        }
    }
}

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
    rerun_requested: std::cell::Cell<bool>,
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
    /// Rebinding to the same `Rc` (pointer equality) does nothing and returns `false`. Otherwise the
    /// slot first commits the new binding — identity, retained `Rc` and a fresh generation token —
    /// and only then releases the previous subscription and owner, outside any `RefCell` borrow.
    /// Releasing either may re-enter the slot (an unsubscribe or an owner's `Drop` that rebinds or
    /// clears it); so may `subscribe`. **The most recently started rebind wins:** after each
    /// re-entry point the call checks that its token is still current and, if a nested call took
    /// over, leaves the slot exactly as that nested call left it (any subscription this call
    /// produced afterwards is dropped). Identity, retained owner, token and subscription therefore
    /// always describe one and the same binding.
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
        self.identity.set(identity);
        let retained =
            owner.map(|owner| Box::new(std::rc::Rc::clone(owner)) as Box<dyn std::any::Any>);
        let previous_owner = std::mem::replace(&mut *self.owner.borrow_mut(), retained);
        let previous_subscription = self.subscription.borrow_mut().take();
        drop(previous_subscription);
        drop(previous_owner);
        if !self.is_current(token) {
            return true;
        }
        if let Some(owner) = owner {
            let subscription = subscribe(owner, token);
            if self.is_current(token) {
                let replaced =
                    std::mem::replace(&mut *self.subscription.borrow_mut(), subscription);
                drop(replaced);
            } else {
                drop(subscription);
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
    /// rebind in the first place. A re-entered request is not discarded: it is recorded, and the
    /// running pass repeats while [`OwnerSlot::take_rerun_request`] reports one, so a real owner
    /// change that happens during the pass is still applied.
    pub fn begin_rebind(&self) -> Option<OwnerSlotRebindGuard<'_>> {
        if self.rebinding.replace(true) {
            self.rerun_requested.set(true);
            None
        } else {
            Some(OwnerSlotRebindGuard(self))
        }
    }

    /// Whether a rebind was requested while the current pass was running (clears the request).
    pub fn take_rerun_request(&self) -> bool {
        self.rerun_requested.replace(false)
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

    /// Issue #468: records `handle`, through which this level reaches itself before it is mounted,
    /// gives the `#[overrides] #[computed]` expressions of this level to the levels that declare
    /// the fields, and continues with its own embedded base. The outermost Component starts it as
    /// soon as it is constructed, so the most-derived expression is the one in effect.
    fn __elwindui_attach_as_base(&self, handle: WeakEmbeddedHandle<Self>)
    where
        Self: Sized;

    /// Issue #468: gives the level that declares the `#[computed]` field `name` another way to
    /// compute it (a `ComputedOverride` of the field's type).
    fn __elwindui_override_computed(&self, name: &str, compute: std::rc::Rc<dyn std::any::Any>);

    /// Issue #468: a value that an override of the `#[computed]` field `name` reads changed. The
    /// declaring level computes the field and what follows it again or, when `notify` is set,
    /// notifies them.
    fn __elwindui_refresh_computed(&self, name: &str, notify: bool);

    /// Issue #462: tells this level and every level below it that a more-derived view root or a
    /// use site gives `names` their initial values, so none of these levels applies its own
    /// initial value to them. Called before those values are set.
    fn __elwindui_claim_initial_values(&self, names: &[&'static str]);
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

/// Issue #468: what an `#[overrides] #[computed]` field computes instead of the declared
/// expression; `None` while the overriding level cannot be reached.
#[doc(hidden)]
pub struct ComputedOverride<T>(pub Box<dyn Fn() -> Option<T>>);

/// Issue #468: runs what follows a change of the base's value. A derived `#[computed]` field and
/// one of its ancestor that read each other would follow one another without end, which no single
/// expansion can see.
#[doc(hidden)]
pub fn computed_follows(depth: &std::cell::Cell<usize>, update: impl FnOnce()) {
    struct Leave<'a>(&'a std::cell::Cell<usize>);
    impl Drop for Leave<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }
    depth.set(depth.get() + 1);
    let _leave = Leave(depth);
    assert!(
        depth.get() < 64,
        "`#[computed]` fields of a component and of what it inherits read each other"
    );
    update();
}

/// Removes the entry of a cancelled subscription from the list of its owner. `active` is already
/// cleared, so its handler never runs again.
///
/// The handler is dropped after the list is released: it may hold other subscriptions to the same
/// owner, which then remove their own entries (a row whose branch reads the same item). The list
/// can still be borrowed while it is itself dropped; the entry goes away with it.
#[doc(hidden)]
pub fn remove_handler<P>(
    handlers: &std::cell::RefCell<
        Vec<(std::rc::Rc<std::cell::Cell<bool>>, std::rc::Rc<dyn Fn(P)>)>,
    >,
    active: &std::rc::Rc<std::cell::Cell<bool>>,
) {
    let removed = match handlers.try_borrow_mut() {
        Ok(mut handlers) => handlers
            .iter()
            .position(|(known, _)| std::rc::Rc::ptr_eq(known, active))
            .map(|index| handlers.remove(index)),
        Err(_) => None,
    };
    drop(removed);
}

/// Issue #468: the overrides of the `#[computed]` fields a Component declares.
#[doc(hidden)]
#[derive(Default)]
pub struct ComputedOverrides(std::cell::RefCell<Vec<(String, std::rc::Rc<dyn std::any::Any>)>>);

impl ComputedOverrides {
    /// The most-derived level installs its override first, and keeps it.
    pub fn install(&self, name: &str, compute: std::rc::Rc<dyn std::any::Any>) {
        let mut overrides = self.0.borrow_mut();
        if !overrides.iter().any(|(known, _)| known == name) {
            overrides.push((name.to_string(), compute));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    pub fn value<T: 'static>(&self, name: &str) -> Option<T> {
        // The expression may read this Component, so nothing is borrowed while it runs.
        let compute = {
            let overrides = self.0.borrow();
            let (_, compute) = overrides.iter().find(|(known, _)| known == name)?;
            std::rc::Rc::clone(compute)
        };
        let compute = compute
            .downcast_ref::<ComputedOverride<T>>()
            .unwrap_or_else(|| panic!("the override of `{name}` has another type"));
        (compute.0)()
    }
}

/// Issue #462: the names further-out levels or a use site gave a composed base their initial
/// values (`EmbeddedViewSync::__elwindui_claim_initial_values`). This level's own initial values
/// for them yield. A later change of a field such a value reads replaces the outer value.
#[doc(hidden)]
#[derive(Default)]
pub struct ClaimedValues(std::cell::RefCell<Vec<(&'static str, bool)>>);

impl ClaimedValues {
    pub fn claim(&self, names: &[&'static str]) {
        let mut claimed = self.0.borrow_mut();
        for name in names {
            if !claimed.iter().any(|(claimed, _)| claimed == name) {
                claimed.push((name, false));
            }
        }
    }

    /// Whether the outer value for `name` is the one in effect.
    pub fn yields(&self, name: &str) -> bool {
        self.0.borrow().contains(&(name, false))
    }

    /// Whether this level replaced an outer value for `name`.
    pub fn is_replaced(&self, name: &str) -> bool {
        self.0.borrow().contains(&(name, true))
    }

    pub fn replace(&self, name: &str) {
        for claimed in self.0.borrow_mut().iter_mut() {
            claimed.1 |= claimed.0 == name;
        }
    }
}

/// Issue #462: the changes of a view's sources between the start of its mount and its own
/// subscriptions, which need the whole view. A child may change a shared source while it is
/// mounted. The view applies exactly these once it has subscribed.
#[doc(hidden)]
#[derive(Default)]
pub struct BuildChanges {
    changes: std::rc::Rc<std::cell::RefCell<Vec<(&'static str, &'static str)>>>,
    subscriptions: std::cell::RefCell<Vec<Subscription>>,
}

#[doc(hidden)]
pub struct BuildChangeRecorder {
    changes: std::rc::Rc<std::cell::RefCell<Vec<(&'static str, &'static str)>>>,
    source: &'static str,
}

impl BuildChangeRecorder {
    pub fn record(&self, property: &'static str) {
        let change = (self.source, property);
        let mut changes = self.changes.borrow_mut();
        if !changes.contains(&change) {
            changes.push(change);
        }
    }
}

impl BuildChanges {
    pub fn observe<S: IntoIterator<Item = Subscription>>(
        &self,
        source: &'static str,
        subscribe: impl FnOnce(BuildChangeRecorder) -> S,
    ) {
        let subscriptions = subscribe(BuildChangeRecorder {
            changes: std::rc::Rc::clone(&self.changes),
            source,
        });
        self.subscriptions.borrow_mut().extend(subscriptions);
    }

    /// A live subscription has just applied this change.
    pub fn applied(&self, source: &str, property: &str) {
        self.changes
            .borrow_mut()
            .retain(|change| *change != (source, property));
    }

    /// Ends the observation and returns the `(source, property)` pairs that changed.
    pub fn finish(&self) -> Vec<(&'static str, &'static str)> {
        let subscriptions = self.subscriptions.take();
        drop(subscriptions);
        self.changes.take()
    }
}

/// Runs the refresh of a view's dynamic regions. An element the refresh builds may change what the
/// view reads while the refresh still holds the regions. Such a change waits (`defer`) and is
/// applied once the regions are complete.
#[doc(hidden)]
#[derive(Default)]
pub struct RegionRefresh {
    running: std::cell::Cell<bool>,
    again: std::cell::Cell<bool>,
    applying: std::cell::Cell<bool>,
    deferred: std::cell::RefCell<Vec<(&'static str, &'static str)>>,
}

impl RegionRefresh {
    /// More passes than any view needs that settles at all.
    pub const MAX_PASSES: usize = 1000;

    /// Keeps a change that arrives during the refresh. `false`: nothing is running, so the caller
    /// applies it.
    pub fn defer(&self, source: &'static str, property: &'static str) -> bool {
        if !self.running.get() {
            return false;
        }
        let mut deferred = self.deferred.borrow_mut();
        if !deferred.contains(&(source, property)) {
            deferred.push((source, property));
        }
        true
    }

    /// `refresh` learns whether this pass repeats an earlier one. `apply` applies the deferred
    /// changes; it may refresh the regions again. A view that is no longer `live` gets neither.
    pub fn run(
        &self,
        live: impl Fn() -> bool,
        refresh: impl Fn(bool),
        apply: impl Fn(Vec<(&'static str, &'static str)>),
    ) {
        struct Reset<'a>(&'a std::cell::Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        if self.running.replace(true) {
            self.again.set(true);
            return;
        }
        let running = Reset(&self.running);
        let repeated = std::cell::Cell::new(false);
        self.settle(|| {
            self.again.set(false);
            if !live() {
                return false;
            }
            refresh(repeated.replace(true));
            self.again.get()
        });
        drop(running);
        if self.applying.replace(true) {
            return;
        }
        let _applying = Reset(&self.applying);
        self.settle(|| {
            let deferred = self.deferred.take();
            let any = !deferred.is_empty() && live();
            if any {
                apply(deferred);
            }
            any
        });
    }

    /// The regions are being refreshed.
    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    /// The arm bindings are current and the regions come next, so what the bindings' own re-sync
    /// asked for needs no further pass.
    pub fn bindings_ready(&self) {
        self.again.set(false);
    }

    fn settle(&self, pass: impl Fn() -> bool) {
        for _ in 0..Self::MAX_PASSES {
            if !pass() {
                return;
            }
        }
        Self::unsettled();
    }

    pub fn unsettled() -> ! {
        panic!(
            "a view never settles: what it shows changes the values that decide what it shows, \
             every time it is shown"
        );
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
    fn claim_initial_values(&self, names: &[&'static str]);
    fn attach_as_base(&self, handle: WeakEmbeddedHandle<T>);
    fn override_computed(&self, name: &str, compute: std::rc::Rc<dyn std::any::Any>);
    fn refresh_computed(&self, name: &str, notify: bool);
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
    fn claim_initial_values(&self, names: &[&'static str]) {
        self.0.__elwindui_claim_initial_values(names);
    }
    fn attach_as_base(&self, handle: WeakEmbeddedHandle<T>) {
        self.0.__elwindui_attach_as_base(handle);
    }
    fn override_computed(&self, name: &str, compute: std::rc::Rc<dyn std::any::Any>) {
        self.0.__elwindui_override_computed(name, compute);
    }
    fn refresh_computed(&self, name: &str, notify: bool) {
        self.0.__elwindui_refresh_computed(name, notify);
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
    fn claim_initial_values(&self, _names: &[&'static str]) {}
    fn attach_as_base(&self, _handle: WeakEmbeddedHandle<T>) {}
    fn override_computed(&self, _name: &str, _compute: std::rc::Rc<dyn std::any::Any>) {}
    fn refresh_computed(&self, _name: &str, _notify: bool) {}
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
    use super::{ObservableExt, OwnerSlot, RegionRefresh, RowObservers, Subscription};

    #[test]
    fn a_repeated_region_pass_updates_only_the_reads_notified_since_the_last_one() {
        let rows = RowObservers::default();
        let log = Rc::new(RefCell::new(Vec::new()));
        rows.notify(&[1]);
        let _subscriptions = [1, 2].map(|read| {
            let log = Rc::clone(&log);
            rows.subscribe(read, Rc::new(move || log.borrow_mut().push(read)))
        });
        rows.repeat_notified(true);
        rows.repeat_notified(true);
        assert_eq!(log.take(), [1]);
        rows.mark_notified(&[2]);
        rows.repeat_notified(false);
        rows.repeat_notified(true);
        assert!(log.take().is_empty());
    }

    #[test]
    fn a_region_refresh_repeats_and_applies_what_arrived_meanwhile() {
        let refresh = RegionRefresh::default();
        assert!(!refresh.defer("#own", "a"));
        let log = RefCell::new(Vec::new());
        refresh.run(
            || true,
            |repeated| {
                log.borrow_mut().push(format!("refresh {repeated}"));
                if !repeated {
                    assert!(refresh.defer("#own", "a"));
                    assert!(refresh.defer("#own", "a"));
                    refresh.run(|| true, |_| unreachable!(), |_| unreachable!());
                }
            },
            |changes| log.borrow_mut().push(format!("apply {changes:?}")),
        );
        assert_eq!(
            log.take(),
            [
                "refresh false",
                "refresh true",
                r##"apply [("#own", "a")]"##
            ]
        );
        assert!(!refresh.defer("#own", "a"));
    }

    #[test]
    fn a_region_refresh_works_again_after_a_panic() {
        let refresh = RegionRefresh::default();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            refresh.run(|| true, |_| panic!("a view fails to build"), |_| {});
        }));
        assert!(panicked.is_err());
        let runs = std::cell::Cell::new(0);
        refresh.run(|| true, |_| runs.set(runs.get() + 1), |_| {});
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn row_observers_run_only_live_callbacks_of_the_notified_reads() {
        let rows = Rc::new(RowObservers::default());
        let log = Rc::new(RefCell::new(Vec::new()));
        let record = |name: &'static str| -> Rc<dyn Fn()> {
            let log = Rc::clone(&log);
            Rc::new(move || log.borrow_mut().push(name))
        };
        let first = rows.subscribe(1, record("first"));
        let _other = rows.subscribe(2, record("other"));
        rows.notify(&[1]);
        assert_eq!(log.take(), ["first"]);
        rows.notify_all();
        assert_eq!(log.take(), ["first", "other"]);
        assert_eq!((rows.revision(1), rows.revision(2)), (2, 1));

        // A callback that removes a later row and adds one: neither runs in this pass.
        let later = Rc::new(RefCell::new(None));
        let added = Rc::new(RefCell::new(None));
        let _remover = rows.subscribe(1, {
            let (rows, later, added) = (Rc::downgrade(&rows), later.clone(), added.clone());
            let added_row = record("added");
            Rc::new(move || {
                later.borrow_mut().take();
                let rows = rows.upgrade().expect("alive");
                *added.borrow_mut() = Some(rows.subscribe(1, added_row.clone()));
            })
        });
        *later.borrow_mut() = Some(rows.subscribe(1, record("later")));
        rows.notify(&[1]);
        assert_eq!(log.take(), ["first"]);

        drop(first);
        drop(added.take());
        assert_eq!(rows.callbacks.borrow().len(), 2);
        // A row may outlive the view.
        let late = rows.subscribe(1, record("late"));
        drop(rows);
        drop(late);
    }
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

    /// A row observes its item, and so does a branch that the row's handler owns.
    #[test]
    fn a_removed_handler_may_own_another_subscription_to_the_same_list() {
        type HandlerEntry = (Rc<Cell<bool>>, Rc<dyn Fn(u8)>);

        fn subscribe(
            handlers: &Rc<RefCell<Vec<HandlerEntry>>>,
            handler: Rc<dyn Fn(u8)>,
        ) -> Subscription {
            let active = Rc::new(Cell::new(true));
            handlers.borrow_mut().push((active.clone(), handler));
            let handlers = handlers.clone();
            Subscription::new(move || {
                active.set(false);
                super::remove_handler(&handlers, &active);
            })
        }

        let handlers = Rc::new(RefCell::new(Vec::new()));
        let inner = subscribe(&handlers, Rc::new(|_| {}));
        let outer = subscribe(&handlers, Rc::new(move |_| _ = &inner));
        assert_eq!(handlers.borrow().len(), 2);
        drop(outer);
        assert!(handlers.borrow().is_empty());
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

    /// Binds `slot` to `owner` with a recording listener; `seen` receives `(label, property)`.
    fn observe_labeled(
        slot: &Rc<OwnerSlot>,
        owner: &Rc<CountingOwner>,
        label: &'static str,
        seen: &Rc<RefCell<Vec<(&'static str, &'static str)>>>,
    ) -> bool {
        let weak_slot = Rc::downgrade(slot);
        let seen = seen.clone();
        slot.rebind(Some(owner), move |owner, token| {
            Some(owner.subscribe_property_changed(move |property| {
                if weak_slot
                    .upgrade()
                    .is_some_and(|slot| slot.is_current(token))
                {
                    seen.borrow_mut().push((label, property));
                }
            }))
        })
    }

    fn assert_bound_to_c_only(
        slot: &Rc<OwnerSlot>,
        a: &CountingOwner,
        b: &CountingOwner,
        c: &Rc<CountingOwner>,
        seen: &Rc<RefCell<Vec<(&'static str, &'static str)>>>,
    ) {
        assert_eq!(a.listeners.borrow().len(), 0, "A was released");
        assert_eq!(
            b.listeners.borrow().len(),
            0,
            "the overtaken B is not subscribed"
        );
        assert_eq!(
            c.listeners.borrow().len(),
            1,
            "exactly one subscription on the winner C"
        );
        assert!(slot.is_current(slot.token()));
        assert!(
            !slot.rebind(Some(c), |_, _| None),
            "the slot's identity is C"
        );
        seen.borrow_mut().clear();
        b.notify("b");
        c.notify("c");
        assert_eq!(
            *seen.borrow(),
            [("C", "c")],
            "only C's notifications are delivered"
        );
    }

    #[test]
    fn owner_slot_rebind_reentered_from_the_old_unsubscribe_ends_on_the_nested_owner() {
        let slot = Rc::new(OwnerSlot::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let a = Rc::new(CountingOwner::default());
        let b = Rc::new(CountingOwner::default());
        let c = Rc::new(CountingOwner::default());
        {
            // A's subscription rebinds the slot to C when it is cancelled.
            let weak_slot = Rc::downgrade(&slot);
            let c = Rc::clone(&c);
            let seen = seen.clone();
            let a_for_subscription = Rc::clone(&a);
            slot.rebind(Some(&a), move |_, _| {
                let inner = a_for_subscription.subscribe_property_changed(|_| {});
                Some(Subscription::new(move || {
                    drop(inner);
                    if let Some(slot) = weak_slot.upgrade() {
                        observe_labeled(&slot, &c, "C", &seen);
                    }
                }))
            });
        }
        assert!(observe_labeled(&slot, &b, "B", &seen));
        assert_bound_to_c_only(&slot, &a, &b, &c, &seen);
    }

    /// An owner whose `Drop` runs a hook, to re-enter a slot while it releases its last `Rc`.
    struct DroppingOwner {
        on_drop: RefCell<Option<Box<dyn FnOnce()>>>,
    }

    impl Drop for DroppingOwner {
        fn drop(&mut self) {
            if let Some(hook) = self.on_drop.borrow_mut().take() {
                hook();
            }
        }
    }

    #[test]
    fn owner_slot_rebind_reentered_from_the_old_owners_drop_ends_on_the_nested_owner() {
        let slot = Rc::new(OwnerSlot::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let a = Rc::new(CountingOwner::default());
        let b = Rc::new(CountingOwner::default());
        let c = Rc::new(CountingOwner::default());
        let dropping = Rc::new(DroppingOwner {
            on_drop: RefCell::new(None),
        });
        {
            let weak_slot = Rc::downgrade(&slot);
            let c = Rc::clone(&c);
            let seen = seen.clone();
            *dropping.on_drop.borrow_mut() = Some(Box::new(move || {
                if let Some(slot) = weak_slot.upgrade() {
                    observe_labeled(&slot, &c, "C", &seen);
                }
            }));
        }
        slot.rebind(Some(&dropping), |_, _| None);
        drop(dropping); // the slot now holds the last `Rc`
        assert!(observe_labeled(&slot, &b, "B", &seen));
        assert_bound_to_c_only(&slot, &a, &b, &c, &seen);
    }

    #[test]
    fn owner_slot_rebind_reentered_from_subscribe_ends_on_the_nested_owner() {
        let slot = Rc::new(OwnerSlot::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let a = Rc::new(CountingOwner::default());
        let b = Rc::new(CountingOwner::default());
        let c = Rc::new(CountingOwner::default());
        observe_labeled(&slot, &a, "A", &seen);
        {
            let weak_slot = Rc::downgrade(&slot);
            let c_inner = Rc::clone(&c);
            let seen_inner = seen.clone();
            let b_for_subscription = Rc::clone(&b);
            slot.rebind(Some(&b), move |_, _| {
                let subscription = b_for_subscription.subscribe_property_changed(|_| {});
                if let Some(slot) = weak_slot.upgrade() {
                    observe_labeled(&slot, &c_inner, "C", &seen_inner);
                }
                Some(subscription)
            });
        }
        assert_bound_to_c_only(&slot, &a, &b, &c, &seen);
    }

    #[test]
    fn owner_slot_clear_reentered_from_the_old_unsubscribe_leaves_the_slot_unbound() {
        let slot = Rc::new(OwnerSlot::new());
        let a = Rc::new(CountingOwner::default());
        let b = Rc::new(CountingOwner::default());
        {
            let weak_slot = Rc::downgrade(&slot);
            slot.rebind(Some(&a), move |_, _| {
                Some(Subscription::new(move || {
                    if let Some(slot) = weak_slot.upgrade() {
                        slot.clear();
                    }
                }))
            });
        }
        let seen = Rc::new(RefCell::new(Vec::new()));
        assert!(observe_labeled(&slot, &b, "B", &seen));
        assert!(!slot.is_bound(), "the nested clear is the final state");
        assert_eq!(b.listeners.borrow().len(), 0);
    }

    #[test]
    fn begin_rebind_records_a_reentered_request_instead_of_discarding_it() {
        let slot = OwnerSlot::new();
        let guard = slot.begin_rebind().expect("first pass starts");
        assert!(slot.begin_rebind().is_none());
        assert!(
            slot.take_rerun_request(),
            "the nested request is kept for the running pass"
        );
        assert!(!slot.take_rerun_request());
        drop(guard);
        assert!(slot.begin_rebind().is_some());
    }
}
