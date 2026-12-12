//! Theme-as-Preset-over-Environment (`docs/specs/theme_environment_spec.md` §3–§6, Issue #96).
//!
//! A Theme is not a second resolution mechanism alongside Environment ([`crate::environment`]) — it
//! is a batch of [`crate::environment::EnvironmentContext::set`] calls. See
//! `docs/design/runtime/theme_environment_design.md` (`## Theme`) for the full rationale, including
//! why there is no separate `EnvironmentOverrides` type and why applying a Theme is scoped to
//! [`crate::environment::EnvironmentContext::application_environment`] only (no per-Window override
//! in this iteration).

use crate::environment::{EnvironmentContext, EnvironmentKey};
use crate::graphics::{Brush, Color};
use crate::reactive::Subscription;
use std::rc::Rc;

thread_local! {
    static PLATFORM_ACCENT: std::cell::RefCell<Option<Rc<dyn Fn() -> Option<Color>>>> =
        const { std::cell::RefCell::new(None) };
    static PLATFORM_APPEARANCE: std::cell::RefCell<Option<Rc<dyn Fn() -> Option<bool>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Backend integration hook: registers the query for whether the platform appearance is dark
/// (macOS `DarkAqua`). Each backend's `init()` calls this on the main thread (Issue #347).
#[doc(hidden)]
pub fn set_platform_appearance_provider(provider: Option<Rc<dyn Fn() -> Option<bool>>>) {
    PLATFORM_APPEARANCE.set(provider);
    notify_platform_appearance_changed();
}

/// Framework-internal application-environment key carrying the last published
/// [`platform_prefers_dark`] value. Not resolvable from the DSL; it changes only through
/// [`notify_platform_appearance_changed`] (`docs/specs/theme_environment_spec.md` §8).
#[doc(hidden)]
pub struct PlatformAppearanceKey;

impl EnvironmentKey for PlatformAppearanceKey {
    type Value = Option<bool>;
    fn default_value() -> Self::Value {
        None
    }
}

/// Backend integration hook: the effective platform appearance may have changed (the OS app mode
/// or a forced `appearance`). Re-queries the provider and publishes the value to
/// [`PlatformAppearanceKey`] only when it differs, so an unchanged notification repaints nothing.
/// Call on the main thread.
#[doc(hidden)]
pub fn notify_platform_appearance_changed() {
    let value = platform_prefers_dark();
    let environment = crate::environment::application_environment();
    if environment.get::<PlatformAppearanceKey>() != value {
        environment.set::<PlatformAppearanceKey>(value);
    }
}

/// Calls `listener` after each change of [`platform_prefers_dark`], the effective native
/// appearance (`docs/specs/theme_environment_spec.md` §8). The effective appearance changes when
/// `appearance` changes or, under [`Appearance::System`], when the OS app mode changes; under a
/// forced appearance an OS change is not reported because the effective value stays the same.
/// The listener is not called at subscription time; read the new value with
/// [`platform_prefers_dark`]. Dropping the returned subscription stops the calls. Main thread.
pub fn observe_platform_appearance(listener: impl Fn() + 'static) -> Subscription {
    crate::environment::application_environment().subscribe::<PlatformAppearanceKey>(listener)
}

/// Whether the current platform appearance is dark, or `None` when no backend provides it.
/// Self-drawn chrome whose text and glyphs are left at the platform default foreground uses this
/// to choose a matching light or dark palette, because that foreground is drawn in the
/// platform's own dynamic color rather than a concrete value it could inspect.
pub fn platform_prefers_dark() -> Option<bool> {
    let provider = PLATFORM_APPEARANCE.with_borrow(Clone::clone);
    provider.and_then(|provider| provider())
}

/// The active [`follow_system_theme`] follower.
struct SystemThemeFollower {
    generation: u64,
    /// Applies the light (`false`) or dark (`true`) Theme to the application environment.
    apply: Rc<dyn Fn(bool, &crate::environment::EnvironmentContext)>,
    _subscription: Subscription,
}

thread_local! {
    static SYSTEM_THEME: std::cell::RefCell<Option<SystemThemeFollower>> =
        const { std::cell::RefCell::new(None) };
    static SYSTEM_THEME_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// A follower application is running; nested requests only mark `SYSTEM_THEME_PENDING`.
    static SYSTEM_THEME_APPLYING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SYSTEM_THEME_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Resets `SYSTEM_THEME_APPLYING`, also during unwinding.
struct ApplyingGuard;
impl Drop for ApplyingGuard {
    fn drop(&mut self) {
        SYSTEM_THEME_APPLYING.set(false);
    }
}

/// Applies the active follower's matching Theme. Non-reentrant: a request made while an
/// application runs (an effective-appearance change, a replacement) is coalesced and served after
/// it, with the newest follower and the latest appearance. No borrow is held across Theme code.
fn run_system_theme_follower() {
    if SYSTEM_THEME_APPLYING.get() {
        SYSTEM_THEME_PENDING.set(true);
        return;
    }
    SYSTEM_THEME_APPLYING.set(true);
    let _applying = ApplyingGuard;
    let environment = crate::environment::application_environment();
    loop {
        SYSTEM_THEME_PENDING.set(false);
        let Some((generation, apply)) = SYSTEM_THEME.with_borrow(|slot| {
            slot.as_ref()
                .map(|follower| (follower.generation, follower.apply.clone()))
        }) else {
            return;
        };
        // A prior forced override goes first, so the choice reads the OS mode. An override that
        // is already `System` is left alone: clearing it would only publish a no-op change.
        if environment.get::<AppearanceEnvironment>() != Appearance::System {
            environment.clear::<AppearanceEnvironment>();
        }
        let dark = platform_prefers_dark() == Some(true);
        {
            // The Theme's own `appearance` write never reaches the application environment.
            let _filter = environment.filter_writes::<AppearanceEnvironment>();
            apply(dark, &environment);
        }
        let current = SYSTEM_THEME.with_borrow(|slot| slot.as_ref().map(|f| f.generation));
        let replaced = current.is_some_and(|active| active != generation);
        let moved = (platform_prefers_dark() == Some(true)) != dark;
        if !(SYSTEM_THEME_PENDING.get() && (replaced || moved || current.is_none())) {
            return;
        }
    }
}

/// Makes the application Theme follow the OS light/dark mode
/// (`docs/specs/theme_environment_spec.md` §8): clears `appearance` so the native appearance is
/// [`Appearance::System`], applies `dark` when [`platform_prefers_dark`] is `Some(true)` and `light`
/// otherwise, and applies the matching Theme again after every effective-appearance change.
///
/// While a supplied Theme is applied, its `appearance` write is dropped at the application
/// environment, so the native appearance stays `System` throughout and nothing observes a
/// temporary forced value. Applications never nest: a change raised while one runs is served
/// once afterwards with the latest value. There is one follower per application: a new call
/// (even from inside a Theme being applied) replaces the previous one, and dropping a replaced
/// handle does not stop the new follower. Dropping the returned subscription stops following
/// and keeps the colors last applied. Applying another Theme does not stop following by itself.
/// Main thread.
pub fn follow_system_theme(
    light: impl Theme + 'static,
    dark: impl Theme + 'static,
) -> Subscription {
    let generation = SYSTEM_THEME_GENERATION.get() + 1;
    SYSTEM_THEME_GENERATION.set(generation);
    let apply: Rc<dyn Fn(bool, &crate::environment::EnvironmentContext)> =
        Rc::new(move |prefers_dark, environment| {
            if prefers_dark {
                dark.apply(environment);
            } else {
                light.apply(environment);
            }
        });
    let subscription = observe_platform_appearance(move || {
        let active = SYSTEM_THEME.with_borrow(|slot| slot.as_ref().map(|f| f.generation));
        if active == Some(generation) {
            run_system_theme_follower();
        }
    });
    let previous = SYSTEM_THEME.replace(Some(SystemThemeFollower {
        generation,
        apply,
        _subscription: subscription,
    }));
    drop(previous);
    if SYSTEM_THEME_APPLYING.get() {
        // Replaced from inside an application: serve the newest follower once it returns.
        SYSTEM_THEME_PENDING.set(true);
    } else {
        run_system_theme_follower();
    }
    Subscription::new(move || {
        let current = SYSTEM_THEME.with_borrow_mut(|slot| {
            if slot
                .as_ref()
                .is_some_and(|follower| follower.generation == generation)
            {
                slot.take()
            } else {
                None
            }
        });
        drop(current);
    })
}

/// Backend integration hook: registers the query for the platform accent color (the Windows user
/// accent, the macOS control accent). Each backend's `init()` calls this on the main thread.
#[doc(hidden)]
pub fn set_platform_accent_provider(provider: Option<Rc<dyn Fn() -> Option<Color>>>) {
    PLATFORM_ACCENT.set(provider);
}

/// The current platform accent color, or `None` when no backend provides one. Self-drawn chrome
/// that must stay visible when `BrushStyle::Primary` resolves to `PlatformDefault` uses this; the
/// semantic resolution itself still never materializes a platform default.
pub fn platform_accent_color() -> Option<Color> {
    let provider = PLATFORM_ACCENT.with_borrow(Clone::clone);
    provider.and_then(|provider| provider())
}

/// The result of resolving a semantic value without materializing a toolkit-owned default.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedValue<T> {
    /// A concrete value that may be assigned to the target property.
    Value(T),
    /// The target property must use its backend, inherited, transparent, or no-paint default.
    PlatformDefault,
}

/// A concrete brush or a semantic brush role resolved through [`EnvironmentContext`].
#[derive(Debug, Clone, PartialEq)]
pub enum BrushStyle {
    /// Uses the contained concrete brush without consulting Environment.
    Value(Brush),
    /// Resolves the framework's primary semantic brush.
    Primary,
    /// Resolves the framework's secondary semantic brush.
    Secondary,
    /// Resolves the framework's tertiary semantic brush.
    Tertiary,
    /// Resolves the ordinary foreground semantic brush.
    Foreground,
    /// Resolves the ordinary background semantic brush.
    Background,
    /// Resolves the top-level window background semantic brush.
    WindowBackground,
    /// Resolves the application accent or tint semantic brush.
    Tint,
    /// Resolves the selection semantic brush.
    Selection,
    /// Resolves the separator semantic brush.
    Separator,
    /// Resolves the placeholder-content semantic brush.
    Placeholder,
    /// Resolves the link semantic brush.
    Link,
    /// Leaves the target property's concrete value to its backend or property default.
    PlatformDefault,
}

macro_rules! semantic_brush_environment_key {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        pub struct $name;

        impl EnvironmentKey for $name {
            type Value = BrushStyle;

            fn default_value() -> Self::Value {
                BrushStyle::PlatformDefault
            }
        }
    };
}

semantic_brush_environment_key!(
    PrimaryBrushEnvironment,
    "Environment Key for [`BrushStyle::Primary`]."
);
semantic_brush_environment_key!(
    SecondaryBrushEnvironment,
    "Environment Key for [`BrushStyle::Secondary`]."
);
semantic_brush_environment_key!(
    TertiaryBrushEnvironment,
    "Environment Key for [`BrushStyle::Tertiary`]."
);
semantic_brush_environment_key!(
    ForegroundBrushEnvironment,
    "Environment Key for [`BrushStyle::Foreground`]."
);
semantic_brush_environment_key!(
    BackgroundBrushEnvironment,
    "Environment Key for [`BrushStyle::Background`]."
);
semantic_brush_environment_key!(
    WindowBackgroundBrushEnvironment,
    "Environment Key for [`BrushStyle::WindowBackground`]."
);
semantic_brush_environment_key!(
    TintBrushEnvironment,
    "Environment Key for [`BrushStyle::Tint`]."
);
semantic_brush_environment_key!(
    SelectionBrushEnvironment,
    "Environment Key for [`BrushStyle::Selection`]."
);
semantic_brush_environment_key!(
    SeparatorBrushEnvironment,
    "Environment Key for [`BrushStyle::Separator`]."
);
semantic_brush_environment_key!(
    PlaceholderBrushEnvironment,
    "Environment Key for [`BrushStyle::Placeholder`]."
);
semantic_brush_environment_key!(
    LinkBrushEnvironment,
    "Environment Key for [`BrushStyle::Link`]."
);

/// The native light/dark appearance an application requests (`theme_environment_spec.md` §6a).
///
/// `System` leaves the native toolkit's own default; `Light` and `Dark` force it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Appearance {
    /// Follow the platform default appearance.
    #[default]
    System,
    /// Force the native light appearance.
    Light,
    /// Force the native dark appearance.
    Dark,
}

/// Framework built-in Environment Key `appearance`, default [`Appearance::System`].
///
/// Backends apply the effective value of the application environment to every native surface;
/// a value set on a derived context is readable but does not change native appearance.
pub struct AppearanceEnvironment;

impl EnvironmentKey for AppearanceEnvironment {
    type Value = Appearance;

    fn default_value() -> Self::Value {
        Appearance::System
    }
}

/// Backend integration hook: calls `apply` with the application environment's current
/// [`Appearance`] now and again after every change. Dropping the returned subscription stops it.
#[doc(hidden)]
pub fn observe_application_appearance(apply: Rc<dyn Fn(Appearance)>) -> Subscription {
    let environment = crate::environment::application_environment();
    apply(environment.get::<AppearanceEnvironment>());
    let observed = environment.clone();
    environment.subscribe::<AppearanceEnvironment>(move || {
        apply(observed.get::<AppearanceEnvironment>());
    })
}

impl BrushStyle {
    /// Resolves this style against the explicitly supplied effective Environment.
    ///
    /// Semantic aliases may reference other semantic roles. A cycle safely resolves to
    /// [`ResolvedValue::PlatformDefault`] instead of panicking or recursing indefinitely.
    pub fn resolve(&self, environment: &EnvironmentContext) -> ResolvedValue<Brush> {
        self.resolve_with_seen(environment, 0)
    }

    fn resolve_with_seen(
        &self,
        environment: &EnvironmentContext,
        seen: u16,
    ) -> ResolvedValue<Brush> {
        match self {
            Self::Value(brush) => ResolvedValue::Value(brush.clone()),
            Self::PlatformDefault => ResolvedValue::PlatformDefault,
            Self::Primary => resolve_role::<PrimaryBrushEnvironment>(environment, seen, 1 << 0),
            Self::Secondary => resolve_role::<SecondaryBrushEnvironment>(environment, seen, 1 << 1),
            Self::Tertiary => resolve_role::<TertiaryBrushEnvironment>(environment, seen, 1 << 2),
            Self::Foreground => {
                resolve_role::<ForegroundBrushEnvironment>(environment, seen, 1 << 3)
            }
            Self::Background => {
                resolve_role::<BackgroundBrushEnvironment>(environment, seen, 1 << 4)
            }
            Self::WindowBackground => {
                resolve_role::<WindowBackgroundBrushEnvironment>(environment, seen, 1 << 5)
            }
            Self::Tint => resolve_role::<TintBrushEnvironment>(environment, seen, 1 << 6),
            Self::Selection => resolve_role::<SelectionBrushEnvironment>(environment, seen, 1 << 7),
            Self::Separator => resolve_role::<SeparatorBrushEnvironment>(environment, seen, 1 << 8),
            Self::Placeholder => {
                resolve_role::<PlaceholderBrushEnvironment>(environment, seen, 1 << 9)
            }
            Self::Link => resolve_role::<LinkBrushEnvironment>(environment, seen, 1 << 10),
        }
    }
}

fn resolve_role<K>(environment: &EnvironmentContext, seen: u16, role: u16) -> ResolvedValue<Brush>
where
    K: EnvironmentKey<Value = BrushStyle>,
{
    if seen & role != 0 {
        return ResolvedValue::PlatformDefault;
    }
    environment
        .get::<K>()
        .resolve_with_seen(environment, seen | role)
}

impl From<Brush> for BrushStyle {
    fn from(value: Brush) -> Self {
        Self::Value(value)
    }
}

impl From<Color> for BrushStyle {
    fn from(value: Color) -> Self {
        Self::Value(value.into())
    }
}

impl From<&str> for BrushStyle {
    fn from(value: &str) -> Self {
        Self::Value(value.into())
    }
}

impl From<String> for BrushStyle {
    fn from(value: String) -> Self {
        Self::Value(value.as_str().into())
    }
}

/// Subscribes one listener to every framework semantic-brush Environment Key.
///
/// This is public only for generated DSL code. Dropping the returned subscriptions unregisters
/// every listener.
#[doc(hidden)]
pub fn subscribe_semantic_brushes(
    environment: &EnvironmentContext,
    listener: Rc<dyn Fn()>,
) -> Vec<Subscription> {
    macro_rules! subscribe {
        ($key:ty) => {{
            let listener = listener.clone();
            environment.subscribe::<$key>(move || listener())
        }};
    }
    vec![
        subscribe!(PrimaryBrushEnvironment),
        subscribe!(SecondaryBrushEnvironment),
        subscribe!(TertiaryBrushEnvironment),
        subscribe!(ForegroundBrushEnvironment),
        subscribe!(BackgroundBrushEnvironment),
        subscribe!(WindowBackgroundBrushEnvironment),
        subscribe!(TintBrushEnvironment),
        subscribe!(SelectionBrushEnvironment),
        subscribe!(SeparatorBrushEnvironment),
        subscribe!(PlaceholderBrushEnvironment),
        subscribe!(LinkBrushEnvironment),
    ]
}

/// Implemented by code generated from `#[elwindui::theme]`. Applying a Theme overrides whichever
/// Environment Keys its `#[theme(value = ..)]` fields target — `docs/specs/theme_environment_spec.md`
/// §3/§4.
pub trait Theme {
    /// Overrides this Theme's Environment values on `env`.
    fn apply(&self, env: &EnvironmentContext);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brush(r: u8, g: u8, b: u8) -> Brush {
        Brush::Solid(Color::rgb(r, g, b))
    }

    #[test]
    fn concrete_brush_resolves_without_environment_materialization() {
        let expected = brush(1, 2, 3);
        assert_eq!(
            BrushStyle::Value(expected.clone()).resolve(&EnvironmentContext::root()),
            ResolvedValue::Value(expected)
        );
    }

    #[test]
    fn unset_semantic_role_resolves_to_platform_default() {
        assert_eq!(
            BrushStyle::Primary.resolve(&EnvironmentContext::root()),
            ResolvedValue::PlatformDefault
        );
    }

    #[test]
    fn semantic_alias_chain_resolves_to_concrete_brush() {
        let environment = EnvironmentContext::root();
        let expected = brush(4, 5, 6);
        environment.set::<PrimaryBrushEnvironment>(BrushStyle::Secondary);
        environment.set::<SecondaryBrushEnvironment>(BrushStyle::Value(expected.clone()));
        assert_eq!(
            BrushStyle::Primary.resolve(&environment),
            ResolvedValue::Value(expected)
        );
    }

    #[test]
    fn semantic_alias_cycle_resolves_to_platform_default() {
        let environment = EnvironmentContext::root();
        environment.set::<PrimaryBrushEnvironment>(BrushStyle::Secondary);
        environment.set::<SecondaryBrushEnvironment>(BrushStyle::Primary);
        assert_eq!(
            BrushStyle::Primary.resolve(&environment),
            ResolvedValue::PlatformDefault
        );
    }

    #[test]
    fn appearance_defaults_to_system() {
        assert_eq!(
            EnvironmentContext::root().get::<AppearanceEnvironment>(),
            Appearance::System
        );
    }

    #[test]
    fn application_appearance_observer_applies_now_and_on_change_until_dropped() {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let environment = crate::environment::application_environment();
        let subscription = {
            let seen = seen.clone();
            observe_application_appearance(Rc::new(move |appearance| {
                seen.borrow_mut().push(appearance)
            }))
        };
        environment.set::<AppearanceEnvironment>(Appearance::Light);
        environment.set::<AppearanceEnvironment>(Appearance::Dark);
        drop(subscription);
        environment.set::<AppearanceEnvironment>(Appearance::Light);
        assert_eq!(
            *seen.borrow(),
            vec![Appearance::System, Appearance::Light, Appearance::Dark]
        );
    }

    #[test]
    fn derived_appearance_does_not_reach_the_application_observer() {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = {
            let seen = seen.clone();
            observe_application_appearance(Rc::new(move |appearance| {
                seen.borrow_mut().push(appearance)
            }))
        };
        let scope = crate::environment::application_environment().derive();
        scope.set::<AppearanceEnvironment>(Appearance::Dark);
        assert_eq!(scope.get::<AppearanceEnvironment>(), Appearance::Dark);
        assert_eq!(*seen.borrow(), vec![Appearance::System]);
    }

    #[test]
    fn platform_appearance_is_published_only_when_it_changes() {
        let dark = Rc::new(std::cell::Cell::new(false));
        let provider_dark = dark.clone();
        set_platform_appearance_provider(Some(Rc::new(move || Some(provider_dark.get()))));
        let calls = Rc::new(std::cell::Cell::new(0));
        let counted = calls.clone();
        let subscription = observe_platform_appearance(move || counted.set(counted.get() + 1));

        notify_platform_appearance_changed();
        assert_eq!(calls.get(), 0, "an unchanged value is not republished");
        dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(calls.get(), 1);
        assert_eq!(
            crate::environment::application_environment().get::<PlatformAppearanceKey>(),
            Some(true)
        );

        drop(subscription);
        dark.set(false);
        notify_platform_appearance_changed();
        assert_eq!(calls.get(), 1, "a dropped subscription is not called");
        set_platform_appearance_provider(None);
    }

    struct FollowMarker;
    impl EnvironmentKey for FollowMarker {
        type Value = &'static str;
        fn default_value() -> Self::Value {
            "none"
        }
    }

    /// A Theme that writes a marker and, like the demo Themes, a forced `appearance`.
    struct MarkerTheme(&'static str, Appearance);
    impl Theme for MarkerTheme {
        fn apply(&self, env: &EnvironmentContext) {
            env.set::<FollowMarker>(self.0);
            env.set::<AppearanceEnvironment>(self.1);
        }
    }

    fn follow_fixture() -> (Rc<std::cell::Cell<bool>>, EnvironmentContext) {
        let dark = Rc::new(std::cell::Cell::new(false));
        let provider_dark = dark.clone();
        set_platform_appearance_provider(Some(Rc::new(move || Some(provider_dark.get()))));
        (dark, crate::environment::application_environment())
    }

    #[test]
    fn follow_system_theme_applies_the_matching_theme_now_and_on_change() {
        let (dark, environment) = follow_fixture();
        let follower = follow_system_theme(
            MarkerTheme("light", Appearance::Light),
            MarkerTheme("dark", Appearance::Dark),
        );
        assert_eq!(environment.get::<FollowMarker>(), "light");
        assert_eq!(
            environment.get::<AppearanceEnvironment>(),
            Appearance::System,
            "a Theme-carried appearance is cleared"
        );

        dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(environment.get::<FollowMarker>(), "dark");
        assert_eq!(
            environment.get::<AppearanceEnvironment>(),
            Appearance::System
        );

        drop(follower);
        dark.set(false);
        notify_platform_appearance_changed();
        assert_eq!(
            environment.get::<FollowMarker>(),
            "dark",
            "a dropped follower keeps the last colors and stops following"
        );
        environment.clear::<FollowMarker>();
        set_platform_appearance_provider(None);
    }

    #[test]
    fn a_new_follower_replaces_the_previous_one_and_a_stale_handle_is_inert() {
        let (dark, environment) = follow_fixture();
        let first = follow_system_theme(
            MarkerTheme("first-light", Appearance::Light),
            MarkerTheme("first-dark", Appearance::Dark),
        );
        let second = follow_system_theme(
            MarkerTheme("second-light", Appearance::Light),
            MarkerTheme("second-dark", Appearance::Dark),
        );
        assert_eq!(environment.get::<FollowMarker>(), "second-light");

        drop(first);
        dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(
            environment.get::<FollowMarker>(),
            "second-dark",
            "only the newest follower runs, and the stale handle did not stop it"
        );

        drop(second);
        dark.set(false);
        notify_platform_appearance_changed();
        assert_eq!(environment.get::<FollowMarker>(), "second-dark");
        environment.clear::<FollowMarker>();
        set_platform_appearance_provider(None);
    }

    /// A provider wired like the real backends: the forced `appearance`, else the OS mode, with
    /// `observe_application_appearance` publishing synchronously. Records every `appearance` value
    /// the application environment publishes.
    struct BackendLike {
        os_dark: Rc<std::cell::Cell<bool>>,
        published: Rc<std::cell::RefCell<Vec<Appearance>>>,
        _forced: Subscription,
        _published: Subscription,
    }

    fn backend_like() -> BackendLike {
        let environment = crate::environment::application_environment();
        let os_dark = Rc::new(std::cell::Cell::new(false));
        let provider_os = os_dark.clone();
        set_platform_appearance_provider(Some(Rc::new(move || {
            Some(
                match crate::environment::application_environment().get::<AppearanceEnvironment>() {
                    Appearance::System => provider_os.get(),
                    Appearance::Light => false,
                    Appearance::Dark => true,
                },
            )
        })));
        let published = Rc::new(std::cell::RefCell::new(Vec::new()));
        let record = published.clone();
        let observed = environment.clone();
        let forced = environment.subscribe::<AppearanceEnvironment>(move || {
            record
                .borrow_mut()
                .push(observed.get::<AppearanceEnvironment>());
        });
        let notify =
            observe_application_appearance(Rc::new(|_| notify_platform_appearance_changed()));
        BackendLike {
            os_dark,
            published,
            _forced: forced,
            _published: notify,
        }
    }

    /// Counts its applications and carries a contradictory `appearance`.
    struct CountingTheme {
        marker: &'static str,
        appearance: Appearance,
        applied: Rc<std::cell::Cell<u32>>,
    }
    impl Theme for CountingTheme {
        fn apply(&self, env: &EnvironmentContext) {
            self.applied.set(self.applied.get() + 1);
            env.set::<FollowMarker>(self.marker);
            env.set::<AppearanceEnvironment>(self.appearance);
        }
    }

    fn reset_follow_fixture() {
        let environment = crate::environment::application_environment();
        environment.clear::<FollowMarker>();
        environment.clear::<AppearanceEnvironment>();
        set_platform_appearance_provider(None);
    }

    /// Issue #370 re-review: with a backend-like provider and Themes carrying the opposite
    /// `appearance`, the follower terminates, selects by the OS mode, never publishes a forced
    /// appearance, and applies the matching Theme once per OS transition.
    #[test]
    fn follower_drops_a_contradictory_theme_appearance_without_recursion() {
        let backend = backend_like();
        let environment = crate::environment::application_environment();
        let light_count = Rc::new(std::cell::Cell::new(0));
        let dark_count = Rc::new(std::cell::Cell::new(0));
        let follower = follow_system_theme(
            CountingTheme {
                marker: "light",
                appearance: Appearance::Dark,
                applied: light_count.clone(),
            },
            CountingTheme {
                marker: "dark",
                appearance: Appearance::Light,
                applied: dark_count.clone(),
            },
        );
        assert_eq!(environment.get::<FollowMarker>(), "light");
        assert_eq!((light_count.get(), dark_count.get()), (1, 0));

        backend.os_dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(environment.get::<FollowMarker>(), "dark");
        assert_eq!(
            (light_count.get(), dark_count.get()),
            (1, 1),
            "one application, no recursion"
        );

        backend.os_dark.set(false);
        notify_platform_appearance_changed();
        assert_eq!(environment.get::<FollowMarker>(), "light");
        assert_eq!((light_count.get(), dark_count.get()), (2, 1));
        assert_eq!(
            environment.get::<AppearanceEnvironment>(),
            Appearance::System
        );
        assert!(
            backend.published.borrow().is_empty(),
            "no forced appearance was ever published: {:?}",
            backend.published.borrow()
        );

        drop(follower);
        reset_follow_fixture();
    }

    /// Issue #370 re-review: a prior explicit override is cleared once, before the Theme is chosen.
    #[test]
    fn follower_clears_a_prior_forced_appearance_before_choosing() {
        let backend = backend_like();
        let environment = crate::environment::application_environment();
        environment.set::<AppearanceEnvironment>(Appearance::Dark);
        backend.published.borrow_mut().clear();
        let light_count = Rc::new(std::cell::Cell::new(0));
        let dark_count = Rc::new(std::cell::Cell::new(0));
        let follower = follow_system_theme(
            CountingTheme {
                marker: "light",
                appearance: Appearance::Light,
                applied: light_count.clone(),
            },
            CountingTheme {
                marker: "dark",
                appearance: Appearance::Dark,
                applied: dark_count.clone(),
            },
        );
        assert_eq!(
            environment.get::<FollowMarker>(),
            "light",
            "chosen by the OS (light)"
        );
        assert_eq!(
            (light_count.get(), dark_count.get()),
            (1, 0),
            "no duplicate application"
        );
        assert_eq!(*backend.published.borrow(), vec![Appearance::System]);
        drop(follower);
        reset_follow_fixture();
    }

    thread_local! {
        static REPLACEMENT: std::cell::RefCell<Option<Subscription>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Replaces the follower from inside its own application.
    struct ReplacingTheme;
    impl Theme for ReplacingTheme {
        fn apply(&self, env: &EnvironmentContext) {
            env.set::<FollowMarker>("replacing");
            if REPLACEMENT.with_borrow(Option::is_none) {
                let newer = follow_system_theme(
                    MarkerTheme("newer-light", Appearance::Dark),
                    MarkerTheme("newer-dark", Appearance::Light),
                );
                REPLACEMENT.set(Some(newer));
            }
        }
    }

    /// Issue #370 re-review: a replacement made during the initial application owns the final
    /// state, and the older handle can neither stop nor overwrite it.
    #[test]
    fn a_follower_replaced_during_its_application_yields_to_the_newer_one() {
        let backend = backend_like();
        let environment = crate::environment::application_environment();
        let older = follow_system_theme(ReplacingTheme, ReplacingTheme);
        assert_eq!(environment.get::<FollowMarker>(), "newer-light");

        drop(older);
        backend.os_dark.set(true);
        notify_platform_appearance_changed();
        assert_eq!(
            environment.get::<FollowMarker>(),
            "newer-dark",
            "the stale handle is inert"
        );
        assert!(backend.published.borrow().is_empty());

        REPLACEMENT.take();
        backend.os_dark.set(false);
        notify_platform_appearance_changed();
        assert_eq!(environment.get::<FollowMarker>(), "newer-dark", "stopped");

        // An ordinary fixed Theme still forces the appearance after the follower is gone.
        MarkerTheme("fixed", Appearance::Dark).apply(&environment);
        assert_eq!(environment.get::<AppearanceEnvironment>(), Appearance::Dark);
        assert_eq!(platform_prefers_dark(), Some(true));
        reset_follow_fixture();
    }
}
