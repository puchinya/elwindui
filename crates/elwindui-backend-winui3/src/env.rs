//! What `elwindui::env` asks Windows (`docs/specs/dsl_spec.md` §8).

use windows::Win32::Globalization::{
    GetLocaleInfoEx, GetUserPreferredUILanguages, LOCALE_IREADINGLAYOUT, MUI_LANGUAGE_NAME,
};
use windows::core::{HSTRING, PWSTR};

/// The display language the user prefers most, as a BCP 47 tag, and whether it is written right to
/// left.
pub fn preferred_language() -> Option<(String, bool)> {
    let language = first_display_language()?;
    // One digit and the terminating null: `1` is right to left.
    let mut layout = [0u16; 2];
    // SAFETY: the name is null-terminated, and the function writes at most the two units given.
    let written = unsafe {
        GetLocaleInfoEx(
            &HSTRING::from(&language),
            LOCALE_IREADINGLAYOUT,
            Some(&mut layout),
        )
    };
    let right_to_left = written > 0 && layout[0] == u16::from(b'1');
    Some((language, right_to_left))
}

fn first_display_language() -> Option<String> {
    let (mut count, mut length) = (0, 0);
    // SAFETY: without a buffer the function only reports the length it needs.
    unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut length) }
        .ok()?;
    let mut names = vec![0u16; length as usize];
    // SAFETY: `names` has room for the `length` units that are passed along with it.
    unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(names.as_mut_ptr())),
            &mut length,
        )
    }
    .ok()?;
    // The names follow each other, each with its own null.
    let first = names.split(|unit| *unit == 0).next()?;
    (!first.is_empty()).then(|| String::from_utf16_lossy(first))
}
