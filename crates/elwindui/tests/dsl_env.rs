//! Issue #468: `elwindui::env` and `cfg!` (`docs/specs/dsl_spec.md` §8).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::ui::{TextBlock, UIElementExt};
use elwindui::env;

/// The example of the specification.
#[elwindui::component]
struct DateLabel {
    #[param(default = env::locale())]
    locale: String,
}

#[elwindui::component]
impl DateLabel {}

#[elwindui::component]
struct TitleBar {
    #[param(default = if cfg!(target_os = "macos") { "traffic-light".to_string() } else { "caption".to_string() })]
    style: String,
}

#[elwindui::component]
impl TitleBar {}

#[elwindui::component(inherits VerticalLayout)]
struct Shown {
    #[param(default = env::locale())]
    locale: String,
    #[param(default = env::direction().to_string())]
    direction: String,
    body: view! {
        TextBlock { text: format!("{locale} {direction}") }
        if cfg!(any()) { TextBlock { text: "never" } }
        TextBlock { text: if cfg!(all()) { "always" } else { "never" } }
    },
}

#[elwindui::component]
impl Shown {}

#[test]
fn a_param_starts_with_what_the_system_says() {
    assert_eq!(DateLabel::new().locale(), env::locale());
    let expected = match cfg!(target_os = "macos") {
        true => "traffic-light",
        false => "caption",
    };
    assert_eq!(TitleBar::new().style(), expected);
    let shown: Vec<String> = Shown::new()
        .visual_children()
        .iter()
        .map(|child| {
            let text = child.as_any().downcast_ref::<TextBlock>().expect("a text");
            text.text.borrow().clone()
        })
        .collect();
    let first = format!("{} {}", env::locale(), env::direction());
    assert_eq!(shown, [first, "always".to_string()]);
}

#[test]
fn the_values_have_the_documented_form() {
    let locale = env::locale();
    let mut parts = locale.split('-');
    let language = parts.next().expect("a tag has a language");
    assert!((2..=3).contains(&language.len()), "{locale}");
    assert!(language.bytes().all(|letter| letter.is_ascii_lowercase()));
    assert!(parts.all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric())));
    assert!(["ltr", "rtl"].contains(&env::direction()));
}

/// The first language of the system settings, as the `defaults` tool reads them.
#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
#[test]
fn macos_answers_with_its_first_language() {
    let output = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .expect("`defaults` is part of macOS");
    let settings = String::from_utf8_lossy(&output.stdout).into_owned();
    // An account that never chose a language has no such setting.
    let Some(first) = settings
        .split(['(', ')', ',', '"', '\n', ' '])
        .find(|part| !part.is_empty())
    else {
        return;
    };
    assert_eq!(env::locale(), first);
    let right_to_left = ["ar", "fa", "he", "ur"].contains(&first.split('-').next().unwrap());
    assert_eq!(env::direction() == "rtl", right_to_left);
}
