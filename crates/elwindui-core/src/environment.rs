//! Typed, reactive UI context values inherited down the component tree.
//!
//! Environment is established at mount, not through ambient thread-local propagation: a generated
//! component's `mount(environment: EnvironmentContext)` (CI-3 of #80) receives its effective
//! context as an explicit argument — today, always `application_environment()` (CI-6 of #80;
//! `EnvironmentContext::current()`/`.enter()`/the ambient stack this module used to expose were
//! removed as part of that issue). See `docs/design/runtime/theme_environment_design.md`
//! (`## Environment`) for the full ownership and propagation model, and
//! `docs/specs/theme_environment_spec.md` §2 for the normative contract.
//!
//! Theme and Environment are separate systems and share no runtime type here — see
//! [`crate::theme`].

use crate::reactive::Subscription;
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// Identifies one Environment value slot. Implemented by types generated from
/// `#[elwindui::environment_key]` (`docs/specs/theme_environment_spec.md` §2).
///
/// Lookup is by `Self`'s `TypeId`, never by name — two keys may share the same `Value` type
/// without colliding.
pub trait EnvironmentKey: 'static {
    /// The value type carried by this key.
    type Value: Clone + 'static;

    /// The value inherited when no context in the chain has ever overridden this key.
    fn default_value() -> Self::Value;
}

/// Built-in accessibility preference consumed by the Core animation runtime. It defaults to
/// `false`; applications may override it on a derived context to make common animations and
/// transitions snap without adding an automatic platform bridge.
pub struct ReduceMotionEnvironment;

impl EnvironmentKey for ReduceMotionEnvironment {
    type Value = bool;

    fn default_value() -> Self::Value {
        false
    }
}

/// A reactive slot for one resolved `EnvironmentKey::Value`. Shared by `Rc` between every
/// `EnvironmentContext` that has not overridden the key (`docs/design/runtime/theme_environment_design.md`).
struct EnvironmentCell<T> {
    value: RefCell<T>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl<T: Clone> EnvironmentCell<T> {
    fn new(value: T) -> Self {
        Self {
            value: RefCell::new(value),
            listeners: RefCell::new(Vec::new()),
        }
    }

    fn get(&self) -> T {
        self.value.borrow().clone()
    }

    fn set(&self, value: T) {
        *self.value.borrow_mut() = value;
        self.notify();
    }

    fn notify(&self) {
        // Snapshot first: a listener may subscribe or cancel its own subscription in response to
        // the change it is being notified of.
        let listeners = self.listeners.borrow().clone();
        for listener in listeners {
            listener();
        }
    }
}

/// Type-erased storage entry, downcast back to `Rc<EnvironmentCell<K::Value>>` at the single
/// call site that put it there, keyed by `K`'s `TypeId`.
type ErasedCell = Rc<dyn Any>;

struct EnvironmentState {
    /// `None` only for the root context; every other context derives from one parent.
    parent: Option<Rc<EnvironmentState>>,
    /// Keys this exact context has overridden (via `set`) or, for the root, lazily materialized
    /// on first resolution. A context with no entry for `K` here defers to `parent`.
    own: RefCell<HashMap<TypeId, ErasedCell>>,
    /// Issue #138: re-resolution hooks of every live subscription on this context *or a
    /// descendant*, by key. A change of this context's own entry for a key (its first override,
    /// or a clear) changes which cell those subscriptions resolve to, so each hook moves its
    /// subscription to the newly effective cell and notifies it.
    topology: RefCell<Vec<(TypeId, Rc<dyn Fn()>)>>,
}

impl EnvironmentState {
    fn new(parent: Option<Rc<EnvironmentState>>) -> Self {
        Self {
            parent,
            own: RefCell::new(HashMap::new()),
            topology: RefCell::new(Vec::new()),
        }
    }

    /// Runs the re-resolution hooks registered for `type_id` (snapshotted: a hook may subscribe,
    /// cancel or re-enter).
    fn topology_changed(&self, type_id: TypeId) {
        let hooks: Vec<Rc<dyn Fn()>> = self
            .topology
            .borrow()
            .iter()
            .filter(|(key, _)| *key == type_id)
            .map(|(_, hook)| hook.clone())
            .collect();
        for hook in hooks {
            hook();
        }
    }
}

impl EnvironmentState {
    fn resolve_cell<K: EnvironmentKey>(self: &Rc<Self>) -> Rc<EnvironmentCell<K::Value>> {
        let type_id = TypeId::of::<K>();
        if let Some(existing) = self.own.borrow().get(&type_id) {
            return downcast_cell::<K>(existing);
        }
        if let Some(parent) = &self.parent {
            return parent.resolve_cell::<K>();
        }
        // Root, first access: materialize and cache the default so every context that shares
        // this key (directly or through `derive`) observes the same cell identity.
        let cell = Rc::new(EnvironmentCell::new(K::default_value()));
        self.own.borrow_mut().insert(type_id, cell.clone());
        cell
    }
}

fn downcast_cell<K: EnvironmentKey>(erased: &ErasedCell) -> Rc<EnvironmentCell<K::Value>> {
    erased
        .clone()
        .downcast::<EnvironmentCell<K::Value>>()
        .unwrap_or_else(|_| {
            panic!(
                "EnvironmentKey `{}` was registered with an incompatible Value type",
                std::any::type_name::<K>()
            )
        })
}

thread_local! {
    /// Active [`WriteFilter`]s: the filtered context's state and key.
    static WRITE_FILTERS: RefCell<Vec<(*const EnvironmentState, TypeId)>> =
        const { RefCell::new(Vec::new()) };
}

/// Guard returned by [`EnvironmentContext::filter_writes`]; ends the filter when dropped.
pub(crate) struct WriteFilter {
    entry: (*const EnvironmentState, TypeId),
    /// Keeps the state alive so its address cannot be reused while filtered.
    _state: Rc<EnvironmentState>,
}

impl Drop for WriteFilter {
    fn drop(&mut self) {
        WRITE_FILTERS.with_borrow_mut(|filters| {
            if let Some(index) = filters.iter().rposition(|entry| *entry == self.entry) {
                filters.remove(index);
            }
        });
    }
}

/// Shared, cheaply-`Clone`-able handle to the Environment values inherited at one point in the
/// component tree (`docs/specs/theme_environment_spec.md` §2).
#[derive(Clone)]
pub struct EnvironmentContext {
    state: Rc<EnvironmentState>,
}

impl std::fmt::Debug for EnvironmentContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EnvironmentContext")
            .field("own_entries", &self.state.own.borrow().len())
            .field("has_parent", &self.state.parent.is_some())
            .finish()
    }
}

impl Default for EnvironmentContext {
    fn default() -> Self {
        Self::root()
    }
}

impl EnvironmentContext {
    /// Creates the root context. Every key resolves to `K::default_value()` until overridden.
    pub fn root() -> Self {
        Self {
            state: Rc::new(EnvironmentState::new(None)),
        }
    }

    /// Resolves the current value of `K` by walking from this context toward the root, returning
    /// the nearest override, or `K::default_value()` if none exists.
    pub fn get<K: EnvironmentKey>(&self) -> K::Value {
        self.state.resolve_cell::<K>().get()
    }

    /// Overrides `K` on this exact context.
    ///
    /// The first call on a given context allocates a new cell decoupled from whatever the parent
    /// chain currently resolves to, so a sibling context (or the parent) is never affected. A
    /// later call on the *same* context that already owns `K` mutates that cell in place instead,
    /// so subscribers already resolved against it observe the change
    /// (`docs/design/runtime/theme_environment_design.md`, "Change propagation").
    pub fn set<K: EnvironmentKey>(&self, value: K::Value) {
        let type_id = TypeId::of::<K>();
        if self.write_is_filtered(type_id) {
            return;
        }
        let existing = self
            .state
            .own
            .borrow()
            .get(&type_id)
            .map(downcast_cell::<K>);
        if let Some(existing) = existing {
            existing.set(value);
            return;
        }
        self.state
            .own
            .borrow_mut()
            .insert(type_id, Rc::new(EnvironmentCell::new(value)));
        // Subscribers here and below that resolved through an ancestor now resolve to this cell.
        self.state.topology_changed(type_id);
    }

    /// Whether an active [`WriteFilter`] drops writes of `type_id` on this exact context.
    fn write_is_filtered(&self, type_id: TypeId) -> bool {
        let state = Rc::as_ptr(&self.state);
        WRITE_FILTERS.with_borrow(|filters| {
            filters
                .iter()
                .any(|(filtered, key)| std::ptr::eq(*filtered, state) && *key == type_id)
        })
    }

    /// Drops every [`set`](Self::set) of `K` on this exact context while the returned guard lives
    /// (Issue #370: `follow_system_theme` applies a Theme without its `appearance`). Derived
    /// contexts, other keys and same-name user keys (distinct types) are unaffected; nothing is
    /// published for a dropped write. Dropping the guard, also during unwinding, ends the filter.
    pub(crate) fn filter_writes<K: EnvironmentKey>(&self) -> WriteFilter {
        let entry = (Rc::as_ptr(&self.state), TypeId::of::<K>());
        WRITE_FILTERS.with_borrow_mut(|filters| filters.push(entry));
        WriteFilter {
            entry,
            _state: self.state.clone(),
        }
    }

    /// Removes this context's own override of `K` (Issue #138), so `K` resolves through the parent
    /// again; live subscribers here and in descendants are moved to the inherited value and
    /// notified. Clearing a key this context does not override does nothing. On the root, the key
    /// returns to `K::default_value()`.
    pub fn clear<K: EnvironmentKey>(&self) {
        let type_id = TypeId::of::<K>();
        let removed = self.state.own.borrow_mut().remove(&type_id);
        if removed.is_some() {
            drop(removed);
            self.state.topology_changed(type_id);
        }
    }

    /// Whether this exact context overrides `K` (a root reports a materialized default).
    pub fn overrides<K: EnvironmentKey>(&self) -> bool {
        self.state.own.borrow().contains_key(&TypeId::of::<K>())
    }

    /// Creates a child context. A key not later overridden on the child continues to resolve to
    /// this context's cell by `Rc` identity; `set` on the child allocates a cell for that key only
    /// (`docs/specs/theme_environment_spec.md` §2, `EnvironmentScope`).
    pub fn derive(&self) -> EnvironmentContext {
        Self {
            state: Rc::new(EnvironmentState::new(Some(self.state.clone()))),
        }
    }

    /// Subscribes to changes of `K` as resolved on this context.
    ///
    /// The subscription follows the *effective* value: besides changes of the cell `K` currently
    /// resolves to, a later first override of `K` on this context or an ancestor, and a `clear`,
    /// move it to the newly effective cell and notify it (Issue #138). Exactly one registration is
    /// eligible at a time: every registration gets its own generation, and the guard it places on
    /// its cell delivers only while the subscription is active *and* that generation is still the
    /// current registration's. A notification snapshot holding a guard of a replaced registration —
    /// even one on a cell the subscription has since returned to (A→B→A) — or taken before a
    /// cancellation is a no-op. `elwindui-codegen` uses this to re-run a `#[environment(name)]` field's dependents;
    /// DSL author code never calls it (`docs/specs/dsl_spec.md` §4).
    #[doc(hidden)]
    pub fn subscribe<K: EnvironmentKey>(&self, listener: impl Fn() + 'static) -> Subscription {
        type CellOf<K> = Rc<EnvironmentCell<<K as EnvironmentKey>::Value>>;
        /// The cell a subscription currently listens to, its guard registered there, and the
        /// registration's generation (registration identity, distinct from cell identity).
        struct Registration<V> {
            cell: Rc<EnvironmentCell<V>>,
            guard: Rc<dyn Fn()>,
            generation: u64,
        }
        let type_id = TypeId::of::<K>();
        let listener: Rc<dyn Fn()> = Rc::new(listener);
        let active: Rc<Cell<bool>> = Rc::new(Cell::new(true));
        let registration: Rc<RefCell<Option<Registration<K::Value>>>> = Rc::new(RefCell::new(None));
        let generations: Rc<Cell<u64>> = Rc::new(Cell::new(0));

        // A guard delivers only while its own registration (by generation) is the current one.
        let make_guard = {
            let listener = listener.clone();
            let active = active.clone();
            let weak_registration = Rc::downgrade(&registration);
            move |generation: u64| -> Rc<dyn Fn()> {
                let listener = listener.clone();
                let active = active.clone();
                let weak_registration = weak_registration.clone();
                Rc::new(move || {
                    if !active.get() {
                        return;
                    }
                    let registration: Option<Rc<RefCell<Option<Registration<K::Value>>>>> =
                        weak_registration.upgrade();
                    let Some(registration) = registration else {
                        return;
                    };
                    let current = {
                        let registered: std::cell::Ref<'_, Option<Registration<K::Value>>> =
                            RefCell::borrow(&registration);
                        let registered: Option<&Registration<K::Value>> =
                            Option::as_ref(&*registered);
                        match registered {
                            Some(current) => current.generation == generation,
                            None => false,
                        }
                    };
                    if current {
                        listener();
                    }
                })
            }
        };
        let make_guard: Rc<dyn Fn(u64) -> Rc<dyn Fn()>> = Rc::new(make_guard);
        let next_generation = {
            let generations = generations.clone();
            move || -> u64 {
                let generation = generations.get() + 1;
                generations.set(generation);
                generation
            }
        };
        let next_generation: Rc<dyn Fn() -> u64> = Rc::new(next_generation);

        let initial: CellOf<K> = self.state.resolve_cell::<K>();
        let initial_generation = next_generation();
        let initial_guard = make_guard(initial_generation);
        initial.listeners.borrow_mut().push(initial_guard.clone());
        *registration.borrow_mut() = Some(Registration {
            cell: initial,
            guard: initial_guard,
            generation: initial_generation,
        });

        // Re-resolution hook, registered on this context and every ancestor.
        let weak_state = Rc::downgrade(&self.state);
        let weak_registration = Rc::downgrade(&registration);
        let hook_active = active.clone();
        let hook_listener = listener.clone();
        let hook_make_guard = make_guard.clone();
        let hook_next_generation = next_generation.clone();
        let hook: Rc<dyn Fn()> = Rc::new(move || {
            if !hook_active.get() {
                return;
            }
            let upgraded_state: Option<Rc<EnvironmentState>> = weak_state.upgrade();
            let upgraded_registration: Option<Rc<RefCell<Option<Registration<K::Value>>>>> =
                weak_registration.upgrade();
            let (Some(state), Some(registration)) = (upgraded_state, upgraded_registration) else {
                return;
            };
            let resolved: CellOf<K> = state.resolve_cell::<K>();
            let unchanged = registration
                .borrow()
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(&current.cell, &resolved));
            if unchanged {
                return;
            }
            // Commit the new registration first: its new generation invalidates every guard of the
            // previous one (on whichever cell) before that registration is released.
            let generation = hook_next_generation();
            let guard = hook_make_guard(generation);
            let previous: Option<Registration<K::Value>> =
                registration.borrow_mut().replace(Registration {
                    cell: resolved.clone(),
                    guard: guard.clone(),
                    generation,
                });
            if let Some(previous) = previous {
                if let Ok(mut listeners) = previous.cell.listeners.try_borrow_mut() {
                    listeners.retain(|registered| !Rc::ptr_eq(registered, &previous.guard));
                }
            }
            resolved.listeners.borrow_mut().push(guard);
            hook_listener();
        });
        let mut chain: Vec<Weak<EnvironmentState>> = Vec::new();
        let mut state: Option<Rc<EnvironmentState>> = Some(self.state.clone());
        while let Some(current_state) = state {
            current_state
                .topology
                .borrow_mut()
                .push((type_id, hook.clone()));
            state = current_state.parent.clone();
            chain.push(Rc::downgrade(&current_state));
        }

        Subscription::new(move || {
            // Invalidate before detaching: a snapshot already taken can no longer deliver.
            active.set(false);
            for state in &chain {
                let state: Option<Rc<EnvironmentState>> = state.upgrade();
                if let Some(state) = state {
                    if let Ok(mut topology) = state.topology.try_borrow_mut() {
                        topology.retain(|(_, registered)| !Rc::ptr_eq(registered, &hook));
                    }
                }
            }
            let current: Option<Registration<K::Value>> = registration.borrow_mut().take();
            if let Some(current) = current {
                if let Ok(mut listeners) = current.cell.listeners.try_borrow_mut() {
                    listeners.retain(|registered| !Rc::ptr_eq(registered, &current.guard));
                }
            }
        })
    }
}

thread_local! {
    static APPLICATION_ENVIRONMENT: EnvironmentContext = EnvironmentContext::root();
}

/// Returns the process's single persistent root [`EnvironmentContext`], lazily created once per
/// thread and reused on every later call — unlike [`EnvironmentContext::root`], which always
/// allocates a new, unrelated state.
///
/// A [`crate::theme::Theme`] applied to this context is what a whole application observes: a
/// generated component's `mount(environment)` (CI-3 of #80) is called with this value directly
/// (CI-6 of #80 — no ambient thread-local propagation is involved; this is a plain, deterministic
/// function call reachable from anywhere, including an event callback with no natural parent
/// Component). Real per-subtree derivation (a component receiving something other than this single
/// process-wide context) is `EnvironmentScope`/Window-override work, not yet implemented.
pub fn application_environment() -> EnvironmentContext {
    APPLICATION_ENVIRONMENT.with(|env| env.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct LocaleKey;
    impl EnvironmentKey for LocaleKey {
        type Value = &'static str;
        fn default_value() -> Self::Value {
            "en-US"
        }
    }

    struct ScaleKey;
    impl EnvironmentKey for ScaleKey {
        type Value = f32;
        fn default_value() -> Self::Value {
            1.0
        }
    }

    /// Issue #370: a write filter drops only `K` on the exact context, publishes nothing, and
    /// ends with its guard, also when the guarded code unwinds.
    #[test]
    fn a_write_filter_drops_only_its_key_on_its_context_until_dropped() {
        let root = EnvironmentContext::root();
        let child = root.derive();
        let notified = Rc::new(Cell::new(0));
        let count = notified.clone();
        let _subscription = root.subscribe::<LocaleKey>(move || count.set(count.get() + 1));
        {
            let _filter = root.filter_writes::<LocaleKey>();
            root.set::<LocaleKey>("ja-JP");
            root.set::<ScaleKey>(2.0);
            child.set::<LocaleKey>("fr-FR");
            assert_eq!(root.get::<LocaleKey>(), "en-US", "filtered write dropped");
            assert_eq!(notified.get(), 0, "nothing published");
            assert_eq!(root.get::<ScaleKey>(), 2.0, "other keys unaffected");
            assert_eq!(
                child.get::<LocaleKey>(),
                "fr-FR",
                "derived contexts unaffected"
            );
        }
        root.set::<LocaleKey>("ja-JP");
        assert_eq!(
            root.get::<LocaleKey>(),
            "ja-JP",
            "filter ended with its guard"
        );

        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _filter = root.filter_writes::<LocaleKey>();
            panic!("theme code failed");
        }));
        assert!(unwound.is_err());
        root.set::<LocaleKey>("de-DE");
        assert_eq!(
            root.get::<LocaleKey>(),
            "de-DE",
            "filter ended during unwinding"
        );
    }

    #[test]
    fn unresolved_key_falls_back_to_default_value() {
        let root = EnvironmentContext::root();
        assert_eq!(root.get::<LocaleKey>(), "en-US");
    }

    #[test]
    fn unmodified_key_shares_cell_identity_across_derive() {
        let root = EnvironmentContext::root();
        // Force the root to materialize the default cell first.
        assert_eq!(root.get::<LocaleKey>(), "en-US");
        let child = root.derive();

        // A change on the root, observed through the still-shared cell, is visible on the child
        // that never overrode the key.
        root.set::<LocaleKey>("ja-JP");
        assert_eq!(child.get::<LocaleKey>(), "ja-JP");
    }

    #[test]
    fn overriding_a_key_on_a_child_does_not_affect_the_parent_or_a_sibling() {
        let root = EnvironmentContext::root();
        let overridden_child = root.derive();
        let plain_sibling = root.derive();

        overridden_child.set::<LocaleKey>("fr-FR");

        assert_eq!(overridden_child.get::<LocaleKey>(), "fr-FR");
        assert_eq!(root.get::<LocaleKey>(), "en-US");
        assert_eq!(plain_sibling.get::<LocaleKey>(), "en-US");
    }

    #[test]
    fn overriding_one_key_does_not_allocate_a_new_cell_for_a_sibling_key() {
        let root = EnvironmentContext::root();
        assert_eq!(root.get::<ScaleKey>(), 1.0);
        let child = root.derive();

        child.set::<LocaleKey>("de-DE");

        // `ScaleKey` was never overridden on `child`; a change on the root must still reach it.
        root.set::<ScaleKey>(2.0);
        assert_eq!(child.get::<ScaleKey>(), 2.0);
    }

    #[test]
    fn subscriber_is_notified_only_for_the_key_it_subscribed_to() {
        let root = EnvironmentContext::root();
        let locale_notifications = Rc::new(Cell::new(0));
        let scale_notifications = Rc::new(Cell::new(0));

        let locale_notifications_for_listener = locale_notifications.clone();
        let _locale_subscription = root.subscribe::<LocaleKey>(move || {
            locale_notifications_for_listener.set(locale_notifications_for_listener.get() + 1);
        });
        let scale_notifications_for_listener = scale_notifications.clone();
        let _scale_subscription = root.subscribe::<ScaleKey>(move || {
            scale_notifications_for_listener.set(scale_notifications_for_listener.get() + 1);
        });

        root.set::<LocaleKey>("ja-JP");
        assert_eq!(locale_notifications.get(), 1);
        assert_eq!(scale_notifications.get(), 0);
    }

    #[test]
    fn overriding_a_key_a_second_time_on_the_same_context_notifies_existing_subscribers() {
        let root = EnvironmentContext::root();
        let child = root.derive();
        child.set::<LocaleKey>("fr-FR");

        let notifications = Rc::new(Cell::new(0));
        let notifications_for_listener = notifications.clone();
        let _subscription = child.subscribe::<LocaleKey>(move || {
            notifications_for_listener.set(notifications_for_listener.get() + 1);
        });

        child.set::<LocaleKey>("it-IT");
        assert_eq!(notifications.get(), 1);
        assert_eq!(child.get::<LocaleKey>(), "it-IT");
        // The parent must remain unaffected by a re-override on the child.
        assert_eq!(root.get::<LocaleKey>(), "en-US");
    }

    #[test]
    fn dropping_the_subscription_stops_further_notifications() {
        let root = EnvironmentContext::root();
        let notifications = Rc::new(Cell::new(0));
        let notifications_for_listener = notifications.clone();
        let subscription = root.subscribe::<LocaleKey>(move || {
            notifications_for_listener.set(notifications_for_listener.get() + 1);
        });

        root.set::<LocaleKey>("ja-JP");
        assert_eq!(notifications.get(), 1);

        drop(subscription);
        root.set::<LocaleKey>("de-DE");
        assert_eq!(notifications.get(), 1);
    }

    #[test]
    fn context_is_cheaply_clonable_and_clones_observe_the_same_state() {
        let root = EnvironmentContext::root();
        let cloned = root.clone();
        root.set::<LocaleKey>("ja-JP");
        assert_eq!(cloned.get::<LocaleKey>(), "ja-JP");
    }

    #[test]
    fn application_environment_is_a_persistent_singleton_reused_across_calls() {
        // CI-6 of #80: `application_environment()` replaces the removed ambient
        // `EnvironmentContext::current()`/`.enter()` stack as the mount-time bridge value — confirm
        // it is the same persistent context every call, unlike `EnvironmentContext::root()` (which
        // always allocates a fresh, unrelated state).
        super::application_environment().set::<LocaleKey>("ja-JP");
        assert_eq!(super::application_environment().get::<LocaleKey>(), "ja-JP");
    }

    fn recorder(
        context: &EnvironmentContext,
        seen: &Rc<RefCell<Vec<&'static str>>>,
    ) -> Subscription {
        let seen = seen.clone();
        let observed = context.clone();
        context.subscribe::<LocaleKey>(move || seen.borrow_mut().push(observed.get::<LocaleKey>()))
    }

    #[test]
    fn a_first_override_after_subscription_moves_the_subscriber_to_the_override() {
        let root = EnvironmentContext::root();
        root.set::<LocaleKey>("en-US");
        let scope = root.derive();
        let child = scope.derive();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _subscription = recorder(&child, &seen);

        scope.set::<LocaleKey>("ja-JP");
        assert_eq!(*seen.borrow(), ["ja-JP"], "the new override is announced");
        root.set::<LocaleKey>("fr-FR");
        assert_eq!(
            *seen.borrow(),
            ["ja-JP"],
            "the inherited value no longer reaches it"
        );
        scope.set::<LocaleKey>("de-DE");
        assert_eq!(*seen.borrow(), ["ja-JP", "de-DE"]);
    }

    #[test]
    fn clear_returns_subscribers_to_the_inherited_value() {
        let root = EnvironmentContext::root();
        root.set::<LocaleKey>("en-US");
        let scope = root.derive();
        scope.set::<LocaleKey>("ja-JP");
        let child = scope.derive();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _subscription = recorder(&child, &seen);

        scope.clear::<LocaleKey>();
        assert_eq!(child.get::<LocaleKey>(), "en-US");
        assert_eq!(*seen.borrow(), ["en-US"]);
        root.set::<LocaleKey>("fr-FR");
        assert_eq!(
            *seen.borrow(),
            ["en-US", "fr-FR"],
            "the inherited cell is followed again"
        );
        assert!(!scope.overrides::<LocaleKey>());
        scope.clear::<LocaleKey>();
        assert_eq!(
            seen.borrow().len(),
            2,
            "clearing a key that is not overridden does nothing"
        );
    }

    #[test]
    fn overriding_one_scope_does_not_affect_a_sibling_or_an_overriding_descendant() {
        let root = EnvironmentContext::root();
        root.set::<LocaleKey>("en-US");
        let left = root.derive();
        let right = root.derive();
        let inner = left.derive();
        inner.set::<LocaleKey>("it-IT");
        let (left_seen, right_seen, inner_seen) = (
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
        );
        let _a = recorder(&left, &left_seen);
        let _b = recorder(&right, &right_seen);
        let _c = recorder(&inner, &inner_seen);

        left.set::<LocaleKey>("ja-JP");
        assert_eq!(*left_seen.borrow(), ["ja-JP"]);
        assert!(
            right_seen.borrow().is_empty(),
            "a sibling scope is unaffected"
        );
        assert!(
            inner_seen.borrow().is_empty(),
            "an overriding descendant keeps its own value"
        );
        left.clear::<LocaleKey>();
        assert_eq!(*left_seen.borrow(), ["ja-JP", "en-US"]);
        assert!(inner_seen.borrow().is_empty());
    }

    #[test]
    fn a_listener_may_clear_or_override_while_being_notified() {
        let root = EnvironmentContext::root();
        root.set::<LocaleKey>("en-US");
        let scope = root.derive();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let reentrant_scope = scope.clone();
        let reentrant_seen = seen.clone();
        let _subscription = scope.subscribe::<LocaleKey>(move || {
            let value = reentrant_scope.get::<LocaleKey>();
            reentrant_seen.borrow_mut().push(value);
            if value == "ja-JP" {
                reentrant_scope.clear::<LocaleKey>();
            }
        });
        scope.set::<LocaleKey>("ja-JP");
        assert_eq!(*seen.borrow(), ["ja-JP", "en-US"]);
        root.set::<LocaleKey>("fr-FR");
        assert_eq!(*seen.borrow(), ["ja-JP", "en-US", "fr-FR"]);
    }

    #[test]
    fn dropping_a_subscription_unregisters_its_hooks_and_listener() {
        let root = EnvironmentContext::root();
        let scope = root.derive();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let subscription = recorder(&scope, &seen);
        assert_eq!(root.state.topology.borrow().len(), 1);
        assert_eq!(scope.state.topology.borrow().len(), 1);
        drop(subscription);
        assert!(root.state.topology.borrow().is_empty());
        assert!(scope.state.topology.borrow().is_empty());
        scope.set::<LocaleKey>("ja-JP");
        root.set::<LocaleKey>("fr-FR");
        assert!(seen.borrow().is_empty());
    }

    #[test]
    fn a_subscriber_migrated_during_a_notification_is_not_notified_again_by_the_old_snapshot() {
        let root = EnvironmentContext::root();
        root.set::<LocaleKey>("en-US");
        let scope = root.derive();
        // First root listener: on the next root update, override the key on `scope`.
        let override_scope = scope.clone();
        let overridden_once = Rc::new(Cell::new(false));
        let _first = root.subscribe::<LocaleKey>(move || {
            if !overridden_once.replace(true) {
                override_scope.set::<LocaleKey>("ja-JP");
            }
        });
        // Second listener, on `scope`, still inheriting the root cell.
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _second = recorder(&scope, &seen);

        root.set::<LocaleKey>("fr-FR");
        assert_eq!(
            *seen.borrow(),
            ["ja-JP"],
            "exactly one callback for the transition; the root snapshot's old guard is stale"
        );
        root.set::<LocaleKey>("de-DE");
        assert_eq!(
            seen.borrow().len(),
            1,
            "the old root cell no longer reaches the scope"
        );
        scope.set::<LocaleKey>("it-IT");
        assert_eq!(*seen.borrow(), ["ja-JP", "it-IT"]);
        scope.clear::<LocaleKey>();
        assert_eq!(*seen.borrow(), ["ja-JP", "it-IT", "de-DE"]);
        root.set::<LocaleKey>("es-ES");
        assert_eq!(*seen.borrow(), ["ja-JP", "it-IT", "de-DE", "es-ES"]);
    }

    #[test]
    fn a_subscriber_returning_to_its_old_cell_during_a_notification_is_not_notified_by_the_old_guard()
     {
        let root = EnvironmentContext::root();
        root.set::<LocaleKey>("en-US");
        let scope = root.derive();
        // First root listener: on the next root update, override the key on `scope` and clear it
        // again, so the scope subscriber goes root (A) -> scope (B) -> root (A).
        let override_scope = scope.clone();
        let toggled_once = Rc::new(Cell::new(false));
        let _first = root.subscribe::<LocaleKey>(move || {
            if !toggled_once.replace(true) {
                override_scope.set::<LocaleKey>("ja-JP");
                override_scope.clear::<LocaleKey>();
            }
        });
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _second = recorder(&scope, &seen);

        root.set::<LocaleKey>("fr-FR");
        assert_eq!(
            *seen.borrow(),
            ["ja-JP", "fr-FR"],
            "one callback per topology transition; the root snapshot's guard of the replaced              registration stays stale although the subscriber is back on that cell"
        );
        root.set::<LocaleKey>("de-DE");
        assert_eq!(
            *seen.borrow(),
            ["ja-JP", "fr-FR", "de-DE"],
            "a later root update is delivered exactly once"
        );
    }

    #[test]
    fn a_subscription_cancelled_during_a_notification_is_not_called_by_that_snapshot() {
        let root = EnvironmentContext::root();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let victim: Rc<RefCell<Option<Subscription>>> = Rc::new(RefCell::new(None));
        let cancel = victim.clone();
        let _first = root.subscribe::<LocaleKey>(move || {
            let taken = cancel.borrow_mut().take();
            drop(taken);
        });
        *victim.borrow_mut() = Some(recorder(&root, &seen));
        root.set::<LocaleKey>("fr-FR");
        assert!(
            seen.borrow().is_empty(),
            "cancelled before its snapshotted call ran"
        );
        root.set::<LocaleKey>("de-DE");
        assert!(seen.borrow().is_empty());
    }
}
