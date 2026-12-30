//! Issue #443: `#[shortcut(..)]` in an application crate that enables the backends only on its
//! `elwindui` dependency and has no `[features]` of its own. The registration must follow the
//! backend `elwindui` was compiled for, never the application crate's features.
//!
//! `deny(unexpected_cfgs)` is part of the regression: generated code that tests a feature this
//! crate does not declare fails to compile here.
#![deny(unexpected_cfgs)]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::input::{Key, KeyChord, KeyModifiers, ShortcutDecl, ShortcutScope};
use elwindui::core::ui::UIElementExt as _;

#[elwindui::component(inherits ContentControl)]
struct Probe {
    #[routed]
    on_toggle: fn(),

    template: template_view!(|templated_parent: Self| { TextBlock { text: "probe" } }),
}

#[elwindui::component]
impl Probe {}

#[elwindui::component(inherits VerticalLayout)]
struct UseSite {
    body: view! {
        #[id("common")]
        let common = Probe {
            #[shortcut("Ctrl+S")]
            on_toggle: || {}
        };
        #[id("per_backend")]
        let per_backend = Probe {
            #[shortcut(winui3: "Ctrl+Y", appkit: "Ctrl+Shift+Z", scope: local)]
            on_toggle: || {}
        };
        #[id("appkit_only")]
        let appkit_only = Probe {
            #[shortcut(appkit: "Ctrl+K")]
            on_toggle: || {}
        };

        common
        per_backend
        appkit_only
    },
}

#[elwindui::component]
impl UseSite {}

fn declared(shortcuts: &[ShortcutDecl]) -> Vec<(KeyChord, ShortcutScope, &'static str)> {
    shortcuts
        .iter()
        .map(|decl| (decl.chord, decl.scope, decl.event_name))
        .collect()
}

fn chord(key: char, modifiers: KeyModifiers) -> KeyChord {
    KeyChord {
        key: Key::Character(key),
        modifiers,
    }
}

const NONE: KeyModifiers = KeyModifiers {
    shift: false,
    control: false,
    alt: false,
    meta: false,
};
const CONTROL: KeyModifiers = KeyModifiers {
    control: true,
    ..NONE
};

#[cfg(target_os = "macos")]
#[test]
fn only_the_appkit_chord_is_registered() {
    let page = UseSite::new();
    // A backend-agnostic `Ctrl` is `Cmd` on macOS; an explicit `appkit:` chord is used as written.
    assert_eq!(
        declared(&page.common().declared_shortcuts()),
        [(
            chord('s', KeyModifiers { meta: true, ..NONE }),
            ShortcutScope::Global,
            "on_toggle"
        )]
    );
    assert_eq!(
        declared(&page.per_backend().declared_shortcuts()),
        [(
            chord(
                'z',
                KeyModifiers {
                    shift: true,
                    ..CONTROL
                }
            ),
            ShortcutScope::Local,
            "on_toggle"
        )]
    );
    assert_eq!(
        declared(&page.appkit_only().declared_shortcuts()),
        [(chord('k', CONTROL), ShortcutScope::Global, "on_toggle")]
    );
}

#[cfg(target_os = "windows")]
#[test]
fn only_the_winui3_chord_is_registered() {
    let page = UseSite::new();
    assert_eq!(
        declared(&page.common().declared_shortcuts()),
        [(chord('s', CONTROL), ShortcutScope::Global, "on_toggle")]
    );
    assert_eq!(
        declared(&page.per_backend().declared_shortcuts()),
        [(chord('y', CONTROL), ShortcutScope::Local, "on_toggle")]
    );
    assert!(declared(&page.appkit_only().declared_shortcuts()).is_empty());
}
