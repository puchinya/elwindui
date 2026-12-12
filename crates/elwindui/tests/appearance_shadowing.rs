//! Issue #370 (PR #372 review): a same-crate `#[elwindui::environment_key(name = appearance)]`
//! shadows the framework built-in `appearance` key for every DSL read and write path. This file is
//! its own test crate, so the user key below is the only same-crate `appearance` declaration.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::Cell;

use elwindui::core::environment::{EnvironmentContext, application_environment};
use elwindui::core::theme::{Appearance, AppearanceEnvironment, Theme};

thread_local! {
    static SCOPED_VALUE: Cell<i32> = const { Cell::new(0) };
}

#[elwindui::environment_key(name = appearance, value = i32, default = 7)]
pub struct UserAppearance;

#[elwindui::theme]
struct UserAppearanceTheme {
    #[theme(value = 42)]
    appearance: i32,
}

#[elwindui::component(inherits VerticalLayout)]
struct UserAppearanceReader {
    #[environment(appearance)]
    appearance: i32,

    body: view! {
        TextBlock { text: format!("{appearance}") }
    },
}

#[elwindui::component]
impl UserAppearanceReader {}

#[elwindui::component(inherits ContentControl)]
struct UserAppearanceScopedChild {
    #[environment(appearance)]
    appearance: i32,

    template: template_view!(|templated_parent: Self| {
        on_mount {
            SCOPED_VALUE.with(|value| value.set(self.appearance()));
        }
        TextBlock { text: "scoped" }
    }),
}

#[elwindui::component]
impl UserAppearanceScopedChild {}

#[elwindui::component(inherits VerticalLayout)]
struct UserAppearanceScopeParent {
    body: view! {
        EnvironmentScope {
            appearance: 99,
            UserAppearanceScopedChild {}
        }
    },
}

#[elwindui::component]
impl UserAppearanceScopeParent {}

#[test]
fn a_theme_field_named_appearance_writes_the_user_key() {
    let environment = EnvironmentContext::root();
    UserAppearanceTheme.apply(&environment);
    assert_eq!(environment.get::<UserAppearance>(), 42);
    assert_eq!(
        environment.get::<AppearanceEnvironment>(),
        Appearance::System,
        "the framework key must stay untouched"
    );
}

#[test]
fn an_environment_field_named_appearance_reads_the_user_key() {
    application_environment().set::<UserAppearance>(5);
    let view = UserAppearanceReader::new();
    assert_eq!(view.appearance(), 5);
    assert_eq!(
        application_environment().get::<AppearanceEnvironment>(),
        Appearance::System
    );
}

#[test]
fn an_environment_scope_write_named_appearance_targets_the_user_key() {
    SCOPED_VALUE.with(|value| value.set(0));
    let _parent = UserAppearanceScopeParent::new();
    assert_eq!(SCOPED_VALUE.with(Cell::get), 99);
    assert_eq!(
        application_environment().get::<AppearanceEnvironment>(),
        Appearance::System
    );
}
