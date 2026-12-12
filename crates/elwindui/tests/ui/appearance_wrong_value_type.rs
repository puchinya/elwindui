// Issue #370: a Theme field writing the built-in `appearance` key must use `Appearance`.
// Issue #375: whether the macro's `cfg(rust_analyzer)` raises `unexpected_cfgs` here depends on the
// host, and trybuild does not carry the workspace `check-cfg`; this fixture only asserts E0308.
#![allow(unexpected_cfgs)]

#[elwindui::theme]
struct WrongAppearanceTheme {
    #[theme(value = true)]
    appearance: bool,
}

fn main() {}
