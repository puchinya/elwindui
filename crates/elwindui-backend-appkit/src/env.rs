//! What `elwindui::env` asks macOS (`docs/specs/dsl_spec.md` §8).

use objc2_foundation::{NSLocale, NSLocaleLanguageDirection};

/// The language the user prefers most, as a BCP 47 tag, and whether it is written right to left.
pub fn preferred_language() -> Option<(String, bool)> {
    let language = NSLocale::preferredLanguages().firstObject()?;
    let direction = NSLocale::characterDirectionForLanguage(&language);
    Some((
        language.to_string(),
        direction == NSLocaleLanguageDirection::RightToLeft,
    ))
}
